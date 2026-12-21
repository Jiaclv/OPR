//! Port of `odoo/tools/pdf/incremental_pdf_merge.py` (unit: tools-h).
//!
//! A utility class that appends new content to an existing PDF via an
//! Incremental Update (ISO 32000-1:2008, Section 7.5.6), without altering the
//! original PDF bytes.
//!
//! (Ref: ISO 32000-1:2008 / https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf)
//!
//! pypdf mutates the reader's object graph in place: modified objects are
//! tracked by `(id, generation)` and written as an incremental update. lopdf
//! objects are owned, so the equivalent model here is:
//!
//! * `IncrementedObjects` holds an owned cell ([`SharedObject`]) per modified
//!   object, keyed by the object's original id;
//! * new objects created for the update are registered in an
//!   [`IndirectObjectsWrapper`]; their references point into a reserved id
//!   range (`WRAPPER_ID_BASE` and above) that cannot collide with real ids;
//! * the traversal (`_traverse_incremented_objects`) assigns final ids to the
//!   wrapper objects and rewrites the references, like pypdf's
//!   `_resolve_indirect_object` sweep;
//! * `update_cached_indirect_object` has no equivalent (lopdf has no
//!   per-object cache; resolution always prefers the incremented copy).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use chrono::Utc;
use lopdf::{Dictionary as PdfDictionary, Object as PdfObject, Stream as PdfStream};
use lopdf::ObjectId;

use odoo::prelude::*;

use super::constants::{PageAttributes as PG, TrailerKeys as TK};
use super::incremental_writer::{serialize_object, IncrementalWriter, PlaceholderTracker};
use super::{as_array_mut, as_dict_mut, doc_dict, text_string, PdfReader};

/// A PDF object cell shared between the modified-objects map and the traversal
/// stack (pypdf relies on object identity; this is the Rust stand-in).
pub type SharedObject = Rc<RefCell<PdfObject>>;

/// Modified objects keyed by `(object_id, generation)`.
pub type IncrementedObjects = BTreeMap<ObjectId, SharedObject>;

/// A rectangle `(x_0, y_0, x_1, y_1)` in page coordinates.
pub type Rect = (f64, f64, f64, f64);

/// First id of the reserved range standing in for pypdf `IndirectObject`s
/// pointing at wrapper objects. Real PDF object ids never reach 2^30.
pub const WRAPPER_ID_BASE: u32 = 0x4000_0000;

fn lopdf_err(context: impl std::fmt::Display, e: lopdf::Error) -> OdooError {
    OdooError::internal(format!("{context}: {e}"))
}

/// The byte content of an object, as pypdf's `hash_value()` (a serialization
/// fingerprint used to deduplicate identical objects).
pub(crate) fn hash_value(object: &PdfObject) -> Vec<u8> {
    let mut out = Vec::new();
    match serialize_object(&mut out, object) {
        Ok(()) => out,
        Err(_) => format!("unserializable:{}", object.enum_variant()).into_bytes(),
    }
}

/// pypdf mutates the reader's objects in place; here the first modification
/// clones the base object into `incremented_objects` and the returned cell then
/// acts as the live object (resolution prefers it over the base copy).
pub fn update_slot(
    reader: &PdfReader,
    incremented_objects: &mut IncrementedObjects,
    id: ObjectId,
) -> SharedObject {
    if let Some(cell) = incremented_objects.get(&id) {
        return cell.clone();
    }
    let object = reader
        .document
        .objects
        .get(&id)
        .cloned()
        .unwrap_or(PdfObject::Null);
    let cell = Rc::new(RefCell::new(object));
    incremented_objects.insert(id, cell.clone());
    cell
}

/// Read access to the live (possibly already modified) object without
/// registering it.
pub fn live_slot(reader: &PdfReader, incremented_objects: &IncrementedObjects, id: ObjectId) -> SharedObject {
    if let Some(cell) = incremented_objects.get(&id) {
        return cell.clone();
    }
    Rc::new(RefCell::new(
        reader
            .document
            .objects
            .get(&id)
            .cloned()
            .unwrap_or(PdfObject::Null),
    ))
}

/// Returns the page's `/MediaBox`, falling back to US Letter when absent.
///
/// ISO 32000-1:2008 (Section 7.7.3.3) requires a `/MediaBox` on every page
/// (own or inherited), but some PDFs omit it entirely. Assume US Letter
/// instead of crashing.
///
/// * `reader`: the document the page belongs to.
/// * `page_id`: the page object to read the media box from.
pub fn get_page_media_box(reader: &PdfReader, page_id: ObjectId) -> [f64; 4] {
    let mut current = Some(page_id);
    while let Some(id) = current {
        let dict = match doc_dict(&reader.document, id) {
            Ok(dict) => dict,
            Err(_) => break,
        };
        if let Some(mediabox) = dict.get(b"MediaBox").and_then(PdfObject::as_array).ok() {
            if let Some(rect) = rect_from_array(mediabox) {
                return rect;
            }
        }
        current = dict.get(b"Parent").and_then(PdfObject::as_reference).ok();
    }
    [0.0, 0.0, 612.0, 792.0]
}

fn rect_from_array(array: &[PdfObject]) -> Option<[f64; 4]> {
    if array.len() != 4 {
        return None;
    }
    let mut rect = [0.0f64; 4];
    for (index, item) in array.iter().enumerate() {
        rect[index] = item.as_float().ok()? as f64;
    }
    Some(rect)
}

/// Returns the smallest integer bounding box `(xmin, ymin, xmax, ymax)` that
/// completely encloses `rect`.
///
/// Coordinates are automatically sorted to handle any corner order. The
/// minimum edges are rounded down (floor) and maximum edges are rounded up
/// (ceil) to ensure no fractional parts of the original rectangle are cropped
/// out.
pub fn outer_bounds(rect: Rect) -> (i64, i64, i64, i64) {
    let x0 = rect.0.min(rect.2);
    let x1 = rect.0.max(rect.2);
    let y0 = rect.1.min(rect.3);
    let y1 = rect.1.max(rect.3);
    (x0.floor() as i64, y0.floor() as i64, x1.ceil() as i64, y1.ceil() as i64)
}

/// Returns the mathematical intersection of `rect` and `bounds`.
///
/// Effectively crops `rect` so it does not extend outside of `bounds`.
/// If the two areas do not overlap, returns None.
pub fn clip_to_bounds(rect: Rect, bounds: (i64, i64, i64, i64)) -> Option<(i64, i64, i64, i64)> {
    let (x0, y0, x1, y1) = outer_bounds(rect);
    let clipped = (
        x0.max(bounds.0),
        y0.max(bounds.1),
        x1.min(bounds.2),
        y1.min(bounds.3),
    );

    if clipped.0 < clipped.2 && clipped.1 < clipped.3 {
        Some(clipped)
    } else {
        None
    }
}

/// Registry for tracking new PDF objects and their indirect references.
/// Assigns IDs and resolves them safely.
///
/// The IDs are internal handles (in the [`WRAPPER_ID_BASE`] range). Every
/// registered object is reassigned a final ID from the target PDF by
/// [`IncrementalPdfMerge::_resolve_indirect_object`], so they never reach the
/// written file and cannot collide with the original PDF's IDs.
pub struct IndirectObjectsWrapper {
    /// The index is the object ID, so ID 0 holds a dead cell. A PDF never
    /// assigns it, it is the head of the free-object list.
    objects: Vec<SharedObject>,
}

impl IndirectObjectsWrapper {
    pub fn new() -> IndirectObjectsWrapper {
        IndirectObjectsWrapper {
            objects: vec![Rc::new(RefCell::new(PdfObject::Null))],
        }
    }

    /// Registers a new object and returns its indirect reference.
    pub fn add_object(&mut self, object: PdfObject) -> PdfObject {
        let id = self.objects.len() as u32;
        self.objects.push(Rc::new(RefCell::new(object)));
        PdfObject::Reference((WRAPPER_ID_BASE + id, 0))
    }

    /// Resolves an indirect reference back to its underlying PDF raw object.
    pub fn get_object(&self, indirect_reference: ObjectId) -> OdooResult<SharedObject> {
        if !Self::is_wrapper_reference(indirect_reference) {
            return Err(OdooError::internal("Wrapper must be self"));
        }
        let index = (indirect_reference.0 - WRAPPER_ID_BASE) as usize;
        self.objects.get(index).cloned().ok_or_else(|| {
            OdooError::internal(format!(
                "wrapper object {} {} is not registered",
                indirect_reference.0, indirect_reference.1
            ))
        })
    }

    /// Whether this reference points into the wrapper's id space.
    pub fn is_wrapper_reference(reference: ObjectId) -> bool {
        reference.0 >= WRAPPER_ID_BASE
    }
}

impl Default for IndirectObjectsWrapper {
    fn default() -> Self {
        Self::new()
    }
}

/// One step of the `_traverse_incremented_objects` work stack.
///
/// pypdf mutates live objects, so a child's remodelling is visible in its
/// parent immediately. Here each direct child is an owned clone, therefore the
/// traversal runs in two phases per frame: the *pre* phase dispatches the
/// children (resolving references), the *post* phase — which pops after the
/// whole subtree — writes the child's final content back into its parent slot,
/// reproducing pypdf's in-place behaviour.
#[derive(Clone)]
struct Frame {
    node: SharedObject,
    parent: Option<SharedObject>,
    key: Option<TraversalKey>,
    grant_parents: Vec<SharedObject>,
    /// Result of `_resolve_indirect_object` for reference frames.
    resolved: Option<PdfObject>,
    post: bool,
}

impl Frame {
    fn root(node: SharedObject) -> Frame {
        Frame {
            node,
            parent: None,
            key: None,
            grant_parents: Vec::new(),
            resolved: None,
            post: false,
        }
    }
}

#[derive(Clone)]
enum TraversalKey {
    Name(Vec<u8>),
    Index(usize),
}

pub struct IncrementalPdfMerge {
    writer: IncrementalWriter,
}

impl IncrementalPdfMerge {
    /// Loads the PDF and seeks to EOF to prepare for appending modifications.
    ///
    /// * `pdf_raw`: the binary content of the original PDF file.
    pub fn new(pdf_raw: &[u8]) -> IncrementalPdfMerge {
        IncrementalPdfMerge {
            writer: IncrementalWriter::new(pdf_raw),
        }
    }

    /// Returns the full binary content of the stream.
    pub fn get_output_stream_value(&self) -> &[u8] {
        self.writer.get_output_stream_value()
    }

    /// Merges the content of an overlay PDF onto the current PDF output stream
    /// as stamp annotations (ISO 32000-1:2008, Section 7.5.6).
    ///
    /// * `overlay_pdf`: the content to be overlaid.
    /// * `overlay_regions`: page index mapped to the rectangles of the overlay
    ///   to expose, in page coordinates. Pages without a rectangle keep their
    ///   annotations untouched.
    /// * `annotations_title`: name assigned to the created annotations.
    pub fn merge_pdf_regions_as_annotations(
        &mut self,
        overlay_pdf: &PdfReader,
        overlay_regions: &BTreeMap<u32, Vec<Rect>>,
        annotations_title: &str,
    ) -> OdooResult<()> {
        // pypdf's IndirectObjects keep a `pdf` back-pointer to the wrapper; here
        // the wrapper must stay alive until the write, so _annotate_pdf_regions
        // returns it.
        let (pdf_reader, mut incremented_objects, wrapper) =
            self._annotate_pdf_regions(overlay_pdf, annotations_title, overlay_regions)?;
        let mut placeholders = PlaceholderTracker::default();
        self.write_incremented_pdf(&pdf_reader, &mut incremented_objects, true, &wrapper, &mut placeholders)?;
        Ok(())
    }

    /// Ensures every page's `/Annots` entry is an indirect object (e.g.
    /// `/Annots 50 0 R`), creating an empty array indirect object if the entry
    /// is missing. Runs as a standalone incremental update.
    pub fn normalize_pages_annotations_to_indirect(&mut self) -> OdooResult<()> {
        let output = self.get_output_stream_value().to_vec();
        let pdf_reader = PdfReader::new(&output)?;
        let mut incremented_objects: IncrementedObjects = BTreeMap::new();

        let mut next_id = self.writer.get_next_object_id(&pdf_reader)?;

        for page_id in pdf_reader.pages() {
            let raw_annots = doc_dict(&pdf_reader.document, page_id)
                .ok()
                .and_then(|page| page.get(b"Annots").cloned().ok());
            if !matches!(raw_annots, Some(PdfObject::Reference(_))) {
                let raw_annots = raw_annots.unwrap_or(PdfObject::Array(Vec::new()));
                incremented_objects.insert((next_id, 0), Rc::new(RefCell::new(raw_annots)));
                let raw_annots_ref = PdfObject::Reference((next_id, 0));
                next_id += 1;

                let page = update_slot(&pdf_reader, &mut incremented_objects, page_id);
                as_dict_mut(&mut page.borrow_mut())?.set(PG::ANNOTS.trim_start_matches('/'), raw_annots_ref);
            }
        }

        let wrapper = IndirectObjectsWrapper::new();
        let mut placeholders = PlaceholderTracker::default();
        self.write_incremented_pdf(&pdf_reader, &mut incremented_objects, false, &wrapper, &mut placeholders)?;
        Ok(())
    }

    /// Embeds overlay_pdf content as locked Stamp Annotations
    /// (ISO 32000-1:2008, Section 12.5) on each page, without touching the
    /// base page's `/Contents` stream.
    ///
    /// The page's drawing is embedded once and every region gets its own
    /// annotation exposing it, so a region is never covered by an annotation
    /// belonging to another one.
    ///
    /// * `overlay_pdf`: the visual content to be stamped.
    /// * `annotations_title`: the title (`/T`) assigned to the stamp annotations.
    /// * `overlay_regions`: page index mapped to the rectangles of the overlay
    ///   to expose, in page coordinates.
    ///
    /// Returns the base `PdfReader`, the modified objects keyed by
    /// `(id, generation)` and the wrapper owning the new annotation objects.
    fn _annotate_pdf_regions(
        &self,
        overlay_pdf: &PdfReader,
        annotations_title: &str,
        overlay_regions: &BTreeMap<u32, Vec<Rect>>,
    ) -> OdooResult<(PdfReader, IncrementedObjects, IndirectObjectsWrapper)> {
        let output = self.get_output_stream_value().to_vec();
        let pdf_reader = PdfReader::new(&output)?;
        let mut indirect_obj_wrapper = IndirectObjectsWrapper::new(); // A temporary Wrapper for new objects, useful for the indirect sweep
        let mut incremented_objects: IncrementedObjects = BTreeMap::new();

        for (page_index, page_id) in pdf_reader.pages().into_iter().enumerate() {
            let page_index = page_index as u32;
            let page_box = get_page_media_box(&pdf_reader, page_id);
            let media_box = outer_bounds((page_box[0], page_box[1], page_box[2], page_box[3]));
            let regions: Vec<(i64, i64, i64, i64)> = overlay_regions
                .get(&page_index)
                .map(|regions| {
                    regions
                        .iter()
                        .filter_map(|region| clip_to_bounds(*region, media_box))
                        .collect()
                })
                .unwrap_or_default();
            if regions.is_empty() {
                continue;
            }

            let overlay_page_id = *overlay_pdf.pages().get(page_index as usize).ok_or_else(|| {
                OdooError::internal(format!("overlay PDF has no page {page_index}"))
            })?;
            // get_contents(): None when the page has no content stream.
            if overlay_pdf.document.get_page_contents(overlay_page_id).is_empty() {
                continue;
            }
            let content_stream = overlay_pdf
                .document
                .get_page_content(overlay_page_id)
                .map_err(|e| OdooError::internal(format!("could not read the overlay page content: {e}")))?;

            let overlay_resources = overlay_pdf
                .document
                .get_dictionary(overlay_page_id)
                .ok()
                .and_then(|page| page.get_deref(b"Resources", &overlay_pdf.document).ok())
                .and_then(|resources| resources.as_dict().ok())
                .map(|resources| resources.clone())
                .unwrap_or_default();

            // Create the Appearance Stream XObject (Section 8.10): Extracts the raw
            // content stream and resources from the overlay page and wraps them in a
            // Form XObject. It holds the drawing of the whole page and is shared by
            // every region below.
            let page_overlay_ref = indirect_obj_wrapper
                .add_object(Self::_build_form_xobject(&content_stream, media_box, overlay_resources));

            let mut annot_refs: Vec<PdfObject> = Vec::new();
            for (region_index, region) in regions.iter().enumerate() {
                // Each region is exposed through its own Form XObject whose `/BBox`
                // equals the annotation `/Rect`. Without a `/Matrix`, the appearance
                // then maps one to one (Section 12.5.5): the shared drawing paints at
                // its original page coordinates and is clipped to the region.
                let mut region_resources = PdfDictionary::new();
                let mut xobjects = PdfDictionary::new();
                xobjects.set("X0", page_overlay_ref.clone());
                region_resources.set("XObject", xobjects);
                let region_overlay =
                    Self::_build_form_xobject(b"q /X0 Do Q", *region, region_resources);

                // Create the Stamp Annotation (Section 12.5.6.12): a `/Stamp`
                // annotation dictionary locked via `/F 196` (Print, NoZoom, NoRotate,
                // ReadOnly), `/Locked`, and `/LockedContents` flags. It also injects
                // essential tracking metadata (`/NM` UUID, `/M` modification date).
                let mut annot_dict = PdfDictionary::new();
                annot_dict.set("Type", "Annot");
                annot_dict.set("Subtype", "Stamp");
                annot_dict.set(
                    "T",
                    text_string(&format!("{annotations_title}_page_{page_index}_{region_index}")),
                );
                annot_dict.set(
                    "Rect",
                    vec![region.0.into(), region.1.into(), region.2.into(), region.3.into()],
                );
                annot_dict.set("F", 196i64);
                annot_dict.set("Locked", true);
                annot_dict.set("LockedContents", true);
                // Appearance Stream (Section 12.5.5): Assigns the Form XObject to the
                // normal appearance state (`/AP << /N ... >>`) of the annotation.
                let mut ap = PdfDictionary::new();
                ap.set("N", indirect_obj_wrapper.add_object(region_overlay));
                annot_dict.set("AP", ap);
                annot_dict.set("P", PdfObject::Reference(page_id));
                annot_dict.set("NM", text_string(&uuid::Uuid::new_v4().to_string()));
                annot_dict.set("M", text_string(&Utc::now().format("D:%Y%m%d%H%M%SZ").to_string()));
                annot_refs.push(indirect_obj_wrapper.add_object(PdfObject::Dictionary(annot_dict)));
            }

            // Attach the Annotations to the Original Page
            let raw_annots = doc_dict(&pdf_reader.document, page_id)
                .ok()
                .and_then(|page| page.get(b"Annots").cloned().ok());
            match raw_annots {
                Some(PdfObject::Reference(raw_annots_id)) => {
                    let annots_array = update_slot(&pdf_reader, &mut incremented_objects, raw_annots_id);
                    {
                        let mut annots = annots_array.borrow_mut();
                        let annots_array = as_array_mut(&mut annots)?;
                        annots_array.extend(annot_refs);
                    }
                }
                raw_annots => {
                    let mut raw_annots = raw_annots.unwrap_or(PdfObject::Array(Vec::new()));
                    match &mut raw_annots {
                        PdfObject::Array(annots_array) => annots_array.extend(annot_refs),
                        _ => {
                            return Err(OdooError::internal(
                                "page /Annots is neither an array nor a reference",
                            ))
                        }
                    }
                    let page = update_slot(&pdf_reader, &mut incremented_objects, page_id);
                    as_dict_mut(&mut page.borrow_mut())?.set(PG::ANNOTS.trim_start_matches('/'), raw_annots);
                }
            }
        }

        Ok((pdf_reader, incremented_objects, indirect_obj_wrapper))
    }

    /// Wraps drawing operators in a Form XObject (ISO 32000-1:2008,
    /// Section 8.10) clipped to `bbox`.
    ///
    /// * `data`: the raw drawing operators.
    /// * `bbox`: the `/BBox` the operators are clipped to, in the form
    ///   coordinate space.
    /// * `resources`: the `/Resources` the operators refer to.
    pub fn _build_form_xobject(
        data: &[u8],
        bbox: (i64, i64, i64, i64),
        resources: PdfDictionary,
    ) -> PdfObject {
        let mut dict = PdfDictionary::new();
        dict.set("Type", "XObject");
        dict.set("Subtype", "Form");
        dict.set("FormType", 1i64);
        dict.set("BBox", vec![bbox.0.into(), bbox.1.into(), bbox.2.into(), bbox.3.into()]);
        dict.set("Resources", resources);
        // The Python code assigns `form_xobject._data` (raw, unfiltered);
        // `Stream::new` fills the /Length the serializer needs.
        PdfObject::Stream(PdfStream::new(dict, data.to_vec()))
    }

    /// Discovers new objects (optionally) and delegates the actual write to the
    /// [`IncrementalWriter`].
    ///
    /// * `pdf_reader`: the reader instance representing the current PDF state.
    /// * `incremented_objects`: modified objects keyed by `(object_id, generation)`.
    /// * `sweep_new_indirect_objects`: when `true`, traverses the object graph
    ///   from `/Root` to discover and register new objects that weren't
    ///   explicitly tracked.
    /// * `wrapper`: the wrapper holding the new objects whose references appear
    ///   in `incremented_objects` (Python reaches it through the objects'
    ///   `pdf` back-pointer; Rust passes it explicitly).
    /// * `placeholders`: records the offsets of the signature placeholders while
    ///   they are serialized.
    pub fn write_incremented_pdf(
        &mut self,
        pdf_reader: &PdfReader,
        incremented_objects: &mut IncrementedObjects,
        sweep_new_indirect_objects: bool,
        wrapper: &IndirectObjectsWrapper,
        placeholders: &mut PlaceholderTracker,
    ) -> OdooResult<Option<BTreeMap<ObjectId, usize>>> {
        if incremented_objects.is_empty() {
            return Ok(None);
        }

        if sweep_new_indirect_objects {
            let next_id = self.writer.get_next_object_id(pdf_reader)?;
            let root_id = pdf_reader
                .document
                .trailer
                .get(b"Root")
                .and_then(PdfObject::as_reference)
                .map_err(|e| lopdf_err(format!("trailer has no {}", TK::ROOT), e))?;
            let catalog = live_slot(pdf_reader, incremented_objects, root_id);
            // The sweep must see the modified copies of the base objects (pypdf
            // mutates the reader's live objects; they live in
            // `incremented_objects` here) and collects the NEW objects in its
            // own map, merged back below.
            let (new_objects, _) =
                self._traverse_incremented_objects(pdf_reader, wrapper, incremented_objects, &catalog, next_id)?;
            for (key, val) in new_objects {
                incremented_objects.insert(key, val);
            }
        }

        self.writer
            .write_incremental_update(pdf_reader, incremented_objects, placeholders)
    }

    /// Recursively traverses the PDF object graph to identify new objects and
    /// update references.
    ///
    /// This method performs a **Depth-First Search (DFS)** starting from the
    /// provided `root` object. Its primary goals are:
    ///
    /// 1.  **Discovery:** identify all reachable objects (dictionaries, arrays, streams).
    /// 2.  **Resolution:** differentiate between existing objects (from the original PDF)
    ///     and new objects (from the overlay).
    /// 3.  **Remapping:** assign valid Object IDs to new objects using
    ///     [`Self::_resolve_indirect_object`].
    /// 4.  **Pointer Fixup:** if a child object is remapped to a new ID, this method
    ///     updates the parent container (Dictionary or Array) to point to the new reference.
    ///
    /// Returns the newly added objects to be incremented at the end of the pdf,
    /// together with the updated `next_id`.
    ///
    /// * `modified_objects`: the modified copies of the reader's objects (the
    ///   live objects pypdf mutates in place); the sweep reads the tree through
    ///   them and never registers base objects in its own result.
    fn _traverse_incremented_objects(
        &self,
        pdf_reader: &PdfReader,
        wrapper: &IndirectObjectsWrapper,
        modified_objects: &IncrementedObjects,
        root: &SharedObject,
        next_id: u32,
    ) -> OdooResult<(IncrementedObjects, u32)> {
        let mut incremented_objects: IncrementedObjects = BTreeMap::new();
        let mut idnum_hash: HashMap<Vec<u8>, ObjectId> = HashMap::new();
        let mut discovered: HashSet<ObjectId> = HashSet::new();
        let mut next_id = next_id;

        let mut stack: Vec<Frame> = vec![Frame::root(root.clone())];

        while let Some(frame) = stack.pop() {
            if !frame.post {
                let data = frame.node.borrow().clone();
                match &data {
                    PdfObject::Dictionary(dict) => {
                        stack.push(Frame {
                            resolved: None,
                            post: true,
                            ..frame.clone()
                        });
                        for (key, value) in dict.clone() {
                            stack.push(Frame {
                                node: Rc::new(RefCell::new(value)),
                                parent: Some(frame.node.clone()),
                                key: Some(TraversalKey::Name(key)),
                                grant_parents: match &frame.parent {
                                    None => Vec::new(),
                                    Some(parent) => {
                                        let mut grant_parents = frame.grant_parents.clone();
                                        grant_parents.push(parent.clone());
                                        grant_parents
                                    }
                                },
                                resolved: None,
                                post: false,
                            });
                        }
                    }
                    PdfObject::Array(array) => {
                        stack.push(Frame {
                            resolved: None,
                            post: true,
                            ..frame.clone()
                        });
                        for (idx, value) in array.iter().enumerate() {
                            stack.push(Frame {
                                node: Rc::new(RefCell::new(value.clone())),
                                parent: Some(frame.node.clone()),
                                key: Some(TraversalKey::Index(idx)),
                                grant_parents: match &frame.parent {
                                    None => Vec::new(),
                                    Some(parent) => {
                                        let mut grant_parents = frame.grant_parents.clone();
                                        grant_parents.push(parent.clone());
                                        grant_parents
                                    }
                                },
                                resolved: None,
                                post: false,
                            });
                        }
                    }
                    PdfObject::Reference(reference) => {
                        let (resolved, real_obj, new_next_id) = self._resolve_indirect_object(
                            pdf_reader,
                            wrapper,
                            modified_objects,
                            *reference,
                            &mut idnum_hash,
                            &mut incremented_objects,
                            next_id,
                        )?;
                        next_id = new_next_id;

                        if discovered.insert(resolved) {
                            if let Some(real_obj) = real_obj {
                                stack.push(Frame::root(real_obj));
                            }
                        }
                        stack.push(Frame {
                            resolved: Some(PdfObject::Reference(resolved)),
                            post: true,
                            ..frame.clone()
                        });
                    }
                    // Scalars and streams only need the parent-update phase.
                    _ => stack.push(Frame {
                        resolved: None,
                        post: true,
                        ..frame.clone()
                    }),
                }
                continue;
            }

            // Post phase: pypdf's `parent[key_or_id] = data` pointer fixup.
            if let (Some(parent), Some(key)) = (frame.parent.clone(), frame.key.clone()) {
                let mut data = match &frame.resolved {
                    Some(resolved) => resolved.clone(),
                    None => frame.node.borrow().clone(),
                };
                if frame.resolved.is_none() && matches!(data, PdfObject::Stream(_)) {
                    // a dictionary value is a stream. streams must be indirect
                    // objects, so we need to change this value.
                    incremented_objects.insert((next_id, 0), frame.node.clone());
                    let data_hash = hash_value(&data);
                    idnum_hash.insert(data_hash, (next_id, 0));
                    next_id += 1;
                    data = PdfObject::Reference((next_id - 1, 0));
                }

                let mut update_hashes: Vec<Vec<u8>> = Vec::new();

                let old_data = match &key {
                    TraversalKey::Index(idx) => parent
                        .borrow()
                        .as_array()
                        .ok()
                        .and_then(|array| array.get(*idx))
                        .map(|item| item.clone()),
                    TraversalKey::Name(name) => parent
                        .borrow()
                        .as_dict()
                        .ok()
                        .and_then(|dict| dict.get(name).ok())
                        .map(|item| item.clone()),
                };
                if old_data.as_ref() != Some(&data) {
                    update_hashes.push(hash_value(&parent.borrow()));
                    update_hashes.extend(
                        frame
                            .grant_parents
                            .iter()
                            .map(|grant_parent| hash_value(&grant_parent.borrow())),
                    );
                    match &key {
                        TraversalKey::Index(idx) => {
                            let mut parent_ref = parent.borrow_mut();
                            let array = as_array_mut(&mut parent_ref)?;
                            array[*idx] = data;
                        }
                        TraversalKey::Name(name) => {
                            let mut parent_ref = parent.borrow_mut();
                            as_dict_mut(&mut parent_ref)?.set(name.clone(), data);
                        }
                    }
                }

                for old_hash in update_hashes {
                    if let Some(indirect_reference) = idnum_hash.remove(&old_hash) {
                        if let Some(indirect_reference_obj) = Self::_get_indirect_object_data(
                            pdf_reader,
                            wrapper,
                            modified_objects,
                            &incremented_objects,
                            indirect_reference,
                        ) {
                            idnum_hash.insert(hash_value(&indirect_reference_obj.borrow()), indirect_reference);
                        }
                    }
                }
            }
        }

        Ok((incremented_objects, next_id))
    }

    /// Resolves an indirect reference to its final Object ID. Preserves the
    /// original ID for existing objects (from `pdf_reader`) and assigns a new
    /// one for foreign objects. Uses `idnum_hash` to deduplicate identical
    /// objects.
    ///
    /// Returns the resolved reference, the live object it points at, and the
    /// (possibly incremented) `next_id`.
    fn _resolve_indirect_object(
        &self,
        pdf_reader: &PdfReader,
        wrapper: &IndirectObjectsWrapper,
        modified_objects: &IncrementedObjects,
        reference: ObjectId,
        idnum_hash: &mut HashMap<Vec<u8>, ObjectId>,
        incremented_objects: &mut IncrementedObjects,
        mut next_id: u32,
    ) -> OdooResult<(ObjectId, Option<SharedObject>, u32)> {
        // The Python `data.pdf.stream.closed` check has no equivalent: lopdf
        // reads whole buffers and the wrapper owns its objects.
        let real_obj = match Self::_get_indirect_object_data(pdf_reader, wrapper, modified_objects, incremented_objects, reference)
        {
            Some(real_obj) => real_obj,
            None => {
                log::warn!(
                    "Unable to resolve [IndirectObject: {} {}], returning NullObject instead",
                    reference.0,
                    reference.1
                );
                Rc::new(RefCell::new(PdfObject::Null))
            }
        };

        let hash_value = hash_value(&real_obj.borrow());

        if let Some(existing) = idnum_hash.get(&hash_value) {
            return Ok((*existing, Some(real_obj), next_id));
        }

        let resolved = if IndirectObjectsWrapper::is_wrapper_reference(reference) {
            // This is a new incremented object in this PDF
            incremented_objects.insert((next_id, 0), real_obj.clone());
            idnum_hash.insert(hash_value, (next_id, 0));
            next_id += 1;
            (next_id - 1, 0)
        } else {
            // An existing object of the original PDF
            idnum_hash.insert(hash_value, reference);
            reference
        };

        Ok((resolved, Some(real_obj), next_id))
    }

    /// Retrieves the underlying PDF object for an indirect reference, checking
    /// the original PDF reader last and falling back to `modified_objects`
    /// (modified base objects, the pypdf "live" copies) and
    /// `incremented_objects` (new objects of this update) first.
    fn _get_indirect_object_data(
        pdf_reader: &PdfReader,
        wrapper: &IndirectObjectsWrapper,
        modified_objects: &IncrementedObjects,
        incremented_objects: &IncrementedObjects,
        indirect_obj: ObjectId,
    ) -> Option<SharedObject> {
        if IndirectObjectsWrapper::is_wrapper_reference(indirect_obj) {
            wrapper.get_object(indirect_obj).ok()
        } else if let Some(cell) = modified_objects.get(&indirect_obj) {
            Some(cell.clone())
        } else if let Some(cell) = incremented_objects.get(&indirect_obj) {
            Some(cell.clone())
        } else {
            pdf_reader
                .document
                .objects
                .get(&indirect_obj)
                .map(|object| Rc::new(RefCell::new(object.clone())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple_pdf(page_count: usize) -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.4");
        doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
        let pages_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Pages",
            "Kids" => Vec::<PdfObject>::new(),
            "Count" => 0i64
        });
        for index in 0..page_count {
            let content = PdfStream::new(
                PdfDictionary::new(),
                format!("BT /F1 12 Tf 72 720 Td (Page {index}) Tj ET").into_bytes(),
            );
            let content_id = doc.add_object(content);
            let page_id = doc.add_object(lopdf::dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "Contents" => content_id,
                "MediaBox" => vec![0i64.into(), 0i64.into(), 612i64.into(), 792i64.into()]
            });
            as_array_mut(
                doc.get_object_mut(pages_id)
                    .and_then(|object| object.as_dict_mut())
                    .and_then(|dict| dict.get_mut(b"Kids"))
                    .unwrap(),
            )
            .unwrap()
            .push(PdfObject::Reference(page_id));
        }
        let catalog_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id
        });
        doc.trailer.set("Root", PdfObject::Reference(catalog_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn outer_bounds_sorts_and_rounds_outwards() {
        assert_eq!(outer_bounds((10.2, 3.7, 20.8, 13.1)), (10, 3, 21, 14));
        // any corner order
        assert_eq!(outer_bounds((20.8, 13.1, 10.2, 3.7)), (10, 3, 21, 14));
    }

    #[test]
    fn clip_to_bounds_intersects() {
        let bounds = (0, 0, 100, 100);
        assert_eq!(clip_to_bounds((10.0, 10.0, 20.0, 20.0), bounds), Some((10, 10, 20, 20)));
        assert_eq!(clip_to_bounds((-5.0, -5.0, 20.0, 20.0), bounds), Some((0, 0, 20, 20)));
        assert_eq!(clip_to_bounds((200.0, 200.0, 300.0, 300.0), bounds), None);
    }

    #[test]
    fn get_page_media_box_falls_back_to_us_letter() {
        let pdf = simple_pdf(1);
        let reader = PdfReader::new(&pdf).unwrap();
        let page_id = reader.pages()[0];
        assert_eq!(get_page_media_box(&reader, page_id), [0.0, 0.0, 612.0, 792.0]);
    }

    #[test]
    fn normalize_pages_annotations_to_indirect_appends_a_valid_update() {
        let base = simple_pdf(2);
        let mut merger = IncrementalPdfMerge::new(&base);
        merger.normalize_pages_annotations_to_indirect().unwrap();

        let output = merger.get_output_stream_value().to_vec();
        // The result is a readable PDF with the same pages.
        let reader = PdfReader::new(&output).unwrap();
        assert_eq!(reader.page_count(), 2);
        // Every page now carries an indirect /Annots (an empty array object).
        for page_id in reader.pages() {
            let page = doc_dict(&reader.document, page_id).unwrap();
            let annots_id = page.get(b"Annots").and_then(PdfObject::as_reference).unwrap();
            let annots_array = reader.document.get_object(annots_id).unwrap();
            assert!(matches!(annots_array, PdfObject::Array(_)));
        }
        // The original bytes are untouched (incremental update appends).
        assert!(output.starts_with(&base[..base.len() / 2]));
    }

    #[test]
    fn merge_pdf_regions_as_annotations_appends_stamps() {
        let base = simple_pdf(1);
        let overlay = PdfReader::new(&simple_pdf(1)).unwrap();
        let mut merger = IncrementalPdfMerge::new(&base);
        let mut regions = BTreeMap::new();
        regions.insert(0u32, vec![(20.0, 20.0, 100.0, 60.0)]);
        merger
            .merge_pdf_regions_as_annotations(&overlay, &regions, "overlay")
            .unwrap();

        let output = merger.get_output_stream_value().to_vec();
        let reader = PdfReader::new(&output).unwrap();
        assert_eq!(reader.page_count(), 1);
        let page_id = reader.pages()[0];
        let annots = reader.document.get_page_annotations(page_id).unwrap();
        assert_eq!(annots.len(), 1);
        assert_eq!(
            annots[0].get(b"Subtype").and_then(PdfObject::as_name).ok(),
            Some(b"Stamp".as_slice())
        );
        assert_eq!(annots[0].get(b"F").and_then(PdfObject::as_i64).ok(), Some(196));
        // The annotation shows the region as its /Rect.
        let rect = annots[0].get(b"Rect").and_then(PdfObject::as_array).unwrap();
        assert_eq!(rect[0].as_float().unwrap(), 20.0);
    }

    #[test]
    fn wrapper_ids_never_collide_with_real_ids() {
        let mut wrapper = IndirectObjectsWrapper::new();
        let reference = wrapper.add_object(PdfObject::Integer(42));
        let id = reference.as_reference().unwrap();
        assert!(IndirectObjectsWrapper::is_wrapper_reference(id));
        let object = wrapper.get_object(id).unwrap();
        assert_eq!(object.borrow().as_i64().ok(), Some(42));
        assert!(wrapper.get_object((1, 0)).is_err());
    }
}
