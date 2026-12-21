//! Port of `odoo/tools/pdf/__init__.py` (unit: tools-h).
//!
//! The Python module wraps pypdf (PyPDF2). This port uses `lopdf` and keeps the
//! pypdf method names and semantics (`PdfReader`, `BrandedFileWriter`,
//! `merge_pdf`, ...). The two-version compatibility shims (`_pypdf.py`,
//! `_pypdf2_2.py`) have no Rust equivalent and are not ported.
//!
//! pypdf subclasses are collapsed: `OdooPdfFileReader` methods live on
//! `PdfReader` and `OdooPdfFileWriter` methods on `BrandedFileWriter`.

use std::collections::HashMap;

use chrono::Utc;
use lopdf::{Document, ObjectId, StringFormat};
use lopdf::{Dictionary as PdfDictionary, Object as PdfObject, Stream as PdfStream};
use md5::Digest;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

pub mod asn1;
pub mod constants;
pub mod incremental_pdf_merge;
pub mod incremental_writer;
pub mod signature;

pub use constants::{CatalogDictionary, InteractiveFormDictEntries, PageAttributes, TrailerKeys};
pub use incremental_pdf_merge::{IndirectObjectsWrapper, IncrementalPdfMerge, IncrementedObjects};
pub use incremental_writer::IncrementalWriter;
pub use signature::{PdfSigner, PreparedSignature};

/// pypdf compatibility alias (`PdfFileWriter = BrandedFileWriter`).
pub type PdfFileWriter = BrandedFileWriter;

/// lopdf stores name objects without their leading `/`; pypdf values keep it
/// (`NameObject("/Sig")`). Convert for the pypdf-shaped results.
fn name_with_slash(name: &[u8]) -> String {
    let name = String::from_utf8_lossy(name);
    if name.starts_with('/') {
        name.into_owned()
    } else {
        format!("/{name}")
    }
}

const _LOGGER_NAME: &str = "odoo.tools.pdf";

/// pypdf's dereference limit, also used for our own object-graph walks.
pub(crate) const DEREF_LIMIT: usize = 128;

pub const DEFAULT_PDF_DATETIME_FORMAT: &str = "D:%Y%m%d%H%M%S+00'00'";

static REGEX_SUBTYPE_UNFORMATED: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\w+/[\w-]+$").expect("valid regex"));
static REGEX_SUBTYPE_FORMATED: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^/\w+#2F[\w-]+$").expect("valid regex"));

/// The digit groups that stay left-to-right inside right-to-left text
/// (`reshape_text`).
static RTL_DIGITS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\d+(?:[.,:/\u{00A0}\u{060C}\u{066B}\u{066C}\u{202F}]\d+)*").expect("valid regex")
});

/// `reportlab.lib.units.cm`: one centimetre expressed in PDF points.
pub const CM: f64 = 72.0 / 2.54;

/// Maximum depth when copying an object graph from one document to another
/// (PDF graphs are far shallower).
const COPY_DEPTH_LIMIT: usize = 128;

// ----------------------------------------------------------
// lopdf error plumbing
// ----------------------------------------------------------

fn lopdf_err(context: impl std::fmt::Display, e: lopdf::Error) -> OdooError {
    OdooError::internal(format!("{context}: {e}"))
}

fn doc_dict(doc: &Document, id: ObjectId) -> OdooResult<&PdfDictionary> {
    doc.get_dictionary(id)
        .map_err(|e| lopdf_err(format!("object {} {}", id.0, id.1), e))
}

fn doc_obj_mut(doc: &mut Document, id: ObjectId) -> OdooResult<&mut PdfObject> {
    doc.get_object_mut(id)
        .map_err(|e| lopdf_err(format!("object {} {}", id.0, id.1), e))
}

fn as_dict_mut(obj: &mut PdfObject) -> OdooResult<&mut PdfDictionary> {
    obj.as_dict_mut().map_err(|e| lopdf_err("expected a dictionary", e))
}

fn as_array_mut(obj: &mut PdfObject) -> OdooResult<&mut Vec<PdfObject>> {
    obj.as_array_mut().map_err(|e| lopdf_err("expected an array", e))
}

// ----------------------------------------------------------
// pypdf helpers kept under their Python names
// ----------------------------------------------------------

/// pypdf's `DictionaryObject.get` is monkeypatched with `_unwrapping_get`:
/// resolve the value through indirect references and return `None` (instead of
/// an error) when the key is absent.
pub fn unwrapping_get<'a>(
    dict: &'a PdfDictionary,
    doc: &'a Document,
    key: &[u8],
) -> Option<&'a PdfObject> {
    dict.get_deref(key, doc).ok()
}

/// `pypdf.generic.create_string_object` for text: ASCII goes out as a literal
/// string, anything else as a UTF-16BE hexadecimal string (what pypdf writes
/// for non-PDFDoc text).
pub fn text_string(text: &str) -> PdfObject {
    if text.is_ascii() {
        PdfObject::string_literal(text.as_bytes().to_vec())
    } else {
        let mut utf16 = Vec::new();
        for unit in text.encode_utf16() {
            utf16.extend_from_slice(&unit.to_be_bytes());
        }
        PdfObject::String(utf16, StringFormat::Hexadecimal)
    }
}

/// `datetime.now().strftime(DEFAULT_PDF_DATETIME_FORMAT)`.
pub fn pdf_datetime_now() -> String {
    Utc::now().format(DEFAULT_PDF_DATETIME_FORMAT).to_string()
}

// ----------------------------------------------------------
// Reader
// ----------------------------------------------------------

/// One entry of `PdfReader.get_fields()`.
pub struct PdfField {
    /// Fully qualified field name (parent /T values joined with "."), like pypdf.
    pub fq_name: String,
    /// The `/FT` of the field, e.g. `/Sig` (read from the field or its kids).
    pub field_type: Option<String>,
    /// Whether a `/V` value is present on the field or on one of its kids.
    pub has_value: bool,
}

/// Port of the pypdf `PdfReader` subclass defined at the top of the module.
///
/// The `strict` argument has no equivalent: lopdf has no strict mode.
pub struct PdfReader {
    /// The parsed document.
    pub document: Document,
    /// The raw bytes the reader was built from (`reader.stream` in pypdf).
    pub raw: Vec<u8>,
}

impl PdfReader {
    /// Load a PDF from its bytes (`PdfReader(io.BytesIO(...))`).
    ///
    /// Encrypted documents with an empty user password are decrypted while
    /// loading, which covers the `self.decrypt('')` call of
    /// `OdooPdfFileReader.get_attachments`.
    pub fn new(stream: &[u8]) -> OdooResult<PdfReader> {
        let document = Document::load_mem(stream)
            .map_err(|e| OdooError::internal(format!("invalid PDF document: {e}")))?;
        Ok(PdfReader {
            document,
            raw: stream.to_vec(),
        })
    }

    /// `reader.pages`: the object ids of the pages, in order.
    pub fn pages(&self) -> Vec<ObjectId> {
        self.document.page_iter().collect()
    }

    pub fn page_count(&self) -> usize {
        self.document.get_pages().len()
    }

    /// `reader.is_encrypted`.
    pub fn is_encrypted(&self) -> bool {
        self.document.is_encrypted()
    }

    /// Follow indirect references (`IndirectObject.get_object()` in pypdf).
    pub(crate) fn dereference<'a>(&'a self, object: &'a PdfObject) -> Option<&'a PdfObject> {
        let mut current = object;
        for _ in 0..DEREF_LIMIT {
            match current {
                PdfObject::Reference(id) => {
                    current = self.document.objects.get(id)?;
                }
                _ => return Some(current),
            }
        }
        None
    }

    /// `reader.get_fields()`: the AcroForm fields with their qualified names.
    ///
    /// pypdf merges the field attributes of parent and terminal kid
    /// dictionaries; here `/FT` and `/V` are read from the field itself first,
    /// then from its kids.
    pub fn get_fields(&self) -> OdooResult<Vec<PdfField>> {
        let catalog = self
            .document
            .catalog()
            .map_err(|e| OdooError::internal(format!("PDF document has no catalog: {e}")))?;
        let acro_form = catalog
            .get_deref(b"AcroForm", &self.document)
            .and_then(PdfObject::as_dict)
            .map_err(|e| OdooError::internal(format!("PDF document has no AcroForm: {e}")))?;
        let fields = acro_form
            .get_deref(b"Fields", &self.document)
            .and_then(PdfObject::as_array)
            .map_err(|e| OdooError::internal(format!("AcroForm has no fields: {e}")))?;

        let mut out = Vec::new();
        for child in fields {
            if let Ok(field_id) = child.as_reference() {
                if let Ok(field) = doc_dict(&self.document, field_id) {
                    self.collect_field(field, String::new(), &mut out);
                }
            }
        }
        Ok(out)
    }

    /// Recursive part of `get_fields`, building the qualified field names.
    fn collect_field(&self, field: &PdfDictionary, prefix: String, out: &mut Vec<PdfField>) {
        // pypdf's _get_qualified_field_name: /TM wins, else the /T chain.
        let own_name = field
            .get(b"TM")
            .or_else(|_| field.get(b"T"))
            .and_then(PdfObject::as_str)
            .ok()
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        let fq_name = match own_name {
            Some(name) if prefix.is_empty() => name,
            Some(name) => format!("{prefix}.{name}"),
            None => prefix.clone(),
        };

        let kids = field
            .get_deref(b"Kids", &self.document)
            .and_then(PdfObject::as_array)
            .ok()
            .cloned();

        let field_type = field
            .get_deref(b"FT", &self.document)
            .and_then(PdfObject::as_name)
            .ok()
            .map(name_with_slash)
            .or_else(|| {
                // Terminal widgets of a split field may be the ones carrying /FT.
                kids.as_ref().and_then(|kids| {
                    kids.iter().find_map(|kid| {
                        let kid_id = kid.as_reference().ok()?;
                        doc_dict(&self.document, kid_id)
                            .ok()?
                            .get_deref(b"FT", &self.document)
                            .and_then(PdfObject::as_name)
                            .ok()
                            .map(name_with_slash)
                    })
                })
            });

        let has_value = field.has(b"V")
            || kids.as_ref().is_some_and(|kids| {
                kids.iter().any(|kid| {
                    kid.as_reference()
                        .ok()
                        .and_then(|kid_id| doc_dict(&self.document, kid_id).ok())
                        .is_some_and(|kid| kid.has(b"V"))
                })
            });

        if field_type.is_some() {
            out.push(PdfField {
                fq_name,
                field_type,
                has_value,
            });
        } else if let Some(kids) = kids {
            for kid in kids {
                if let Ok(kid_id) = kid.as_reference() {
                    if let Ok(kid_dict) = doc_dict(&self.document, kid_id) {
                        self.collect_field(kid_dict, fq_name.clone(), out);
                    }
                }
            }
        }
    }

    /// `OdooPdfFileReader.get_attachments()`: the files embedded in the PDF.
    ///
    /// The Python method is a generator that swallows every error and yields
    /// nothing for a malformed document; here the result is an eager vector
    /// with the same empty-on-error behaviour.
    pub fn get_attachments(&self) -> Vec<(String, Vec<u8>)> {
        // self.trailer["/Root"].get("/Names", {}).get("/EmbeddedFiles", {})
        let file_path = self
            .document
            .catalog()
            .ok()
            .and_then(|root| unwrapping_get(root, &self.document, b"Names"))
            .and_then(|names| self.dereference(names))
            .and_then(|names| names.as_dict().ok())
            .and_then(|names_dict| unwrapping_get(names_dict, &self.document, b"EmbeddedFiles"))
            .and_then(|embedded| self.dereference(embedded))
            .and_then(|embedded| embedded.as_dict().ok());
        let file_path = match file_path {
            // `if not file_path: return []`
            Some(file_path) if !file_path.is_empty() => file_path,
            _ => return Vec::new(),
        };

        let mut visited_nodes = std::collections::HashSet::new();
        let mut attachments = Vec::new();
        if self.traverse_attachment_nodes(file_path, &mut visited_nodes, &mut attachments) {
            attachments
        } else {
            // malformed pdf (i.e. invalid xref page)
            Vec::new()
        }
    }

    /// `_traverse_nodes`, walking the embedded-files name tree.
    ///
    /// Returns false when the traversal failed (the Python `except Exception`
    /// falls back to `[]`); individual attachments whose dictionaries are
    /// incomplete are skipped like in Python.
    fn traverse_attachment_nodes(
        &self,
        obj: &PdfDictionary,
        visited_nodes: &mut std::collections::HashSet<ObjectId>,
        out: &mut Vec<(String, Vec<u8>)>,
    ) -> bool {
        let names = match unwrapping_get(obj, &self.document, b"Names") {
            Some(PdfObject::Array(array)) => array.clone(),
            Some(_) => return false,
            None => Vec::new(),
        };
        for attachment in names.iter().skip(1).step_by(2) {
            let attachment = match self.dereference(attachment) {
                Some(PdfObject::Dictionary(dict)) => dict,
                _ => continue, // KeyError/AttributeError -> continue
            };
            let name = match attachment.get(b"F").and_then(PdfObject::as_str) {
                Ok(name) => String::from_utf8_lossy(name).into_owned(),
                Err(_) => continue,
            };
            let data = match attachment
                .get(b"EF")
                .and_then(PdfObject::as_dict)
                .and_then(|ef| ef.get(b"F"))
            {
                Ok(entry) => match self.dereference(entry) {
                    Some(PdfObject::Stream(stream)) => match stream.decompressed_content() {
                        Ok(data) => data,
                        Err(_) => stream.content.clone(),
                    },
                    _ => continue,
                },
                Err(_) => continue,
            };
            out.push((name, data));
        }
        let kids = match unwrapping_get(obj, &self.document, b"Kids") {
            Some(PdfObject::Array(array)) => array.clone(),
            Some(_) => return false,
            None => Vec::new(),
        };
        for kid in kids {
            let kid_id = match kid.as_reference() {
                Ok(id) => id,
                Err(_) => continue,
            };
            if visited_nodes.contains(&kid_id) {
                continue;
            }
            visited_nodes.insert(kid_id);
            let kid_dict = match doc_dict(&self.document, kid_id) {
                Ok(dict) => dict,
                Err(_) => return false,
            };
            if !self.traverse_attachment_nodes(kid_dict, visited_nodes, out) {
                return false;
            }
        }
        true
    }
}

// ----------------------------------------------------------
// Writer
// ----------------------------------------------------------

/// Port of `BrandedFileWriter` (and of the `OdooPdfFileWriter` subclass).
///
/// pypdf's `PdfWriter` starts with a fresh document; `clone_reader_document_root`
/// replaces it with (a copy of) a reader's document.
pub struct BrandedFileWriter {
    /// The document being written.
    pub document: Document,
    /// `OdooPdfFileWriter.is_pdfa`.
    pub is_pdfa: bool,
    /// `OdooPdfFileWriter._reader`: the reader the root was cloned from, when
    /// any (used to hash the original bytes for the PDF/A document ID).
    pub reader: Option<PdfReader>,
    /// Object id of the `/Pages` tree new pages are appended to.
    pages_tree: ObjectId,
}

impl BrandedFileWriter {
    /// `PdfFileWriter()`: an empty document with a catalog and a pages tree.
    pub fn new() -> OdooResult<BrandedFileWriter> {
        let mut document = Document::with_version("1.4");
        let pages_tree = document.add_object(lopdf::dictionary! {
            "Type" => "Pages",
            "Kids" => Vec::<PdfObject>::new(),
            "Count" => 0i64
        });
        let catalog_id = document.add_object(lopdf::dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_tree
        });
        document.trailer.set("Root", PdfObject::Reference(catalog_id));
        Ok(BrandedFileWriter {
            document,
            is_pdfa: false,
            reader: None,
            pages_tree,
        })
    }

    /// `writer.pages`: object ids of the pages in order.
    pub fn pages(&self) -> Vec<ObjectId> {
        self.document.page_iter().collect()
    }

    /// Object id of the `/Pages` tree pages are appended to.
    pub(crate) fn pages_tree_id(&self) -> ObjectId {
        self.pages_tree
    }

    fn catalog_id(&self) -> OdooResult<ObjectId> {
        self.document
            .trailer
            .get(b"Root")
            .and_then(PdfObject::as_reference)
            .map_err(|e| OdooError::internal(format!("PDF writer has no document catalog: {e}")))
    }

    /// `writer.append_pages_from_reader(reader)`: deep-copy every page of the
    /// reader into this writer (shared resources are copied once).
    pub fn append_pages_from_reader(&mut self, reader: &PdfReader) -> OdooResult<()> {
        for page_id in reader.pages() {
            self.add_page(reader, page_id)?;
        }
        Ok(())
    }

    /// `writer.add_page(page)`: deep-copy one page of `reader` into the writer.
    pub fn add_page(&mut self, reader: &PdfReader, page_id: ObjectId) -> OdooResult<()> {
        let mut memo = HashMap::new();
        let new_page = copy_object(&reader.document, &mut self.document, page_id, &mut memo, 0)?;
        {
            let page_dict = as_dict_mut(doc_obj_mut(&mut self.document, new_page)?)?;
            page_dict.set("Parent", PdfObject::Reference(self.pages_tree));
        }
        self.push_page(new_page)
    }

    /// Register an already-copied page in the writer's pages tree.
    pub(crate) fn push_page(&mut self, new_page: ObjectId) -> OdooResult<()> {
        let pages_dict = as_dict_mut(doc_obj_mut(&mut self.document, self.pages_tree)?)?;
        let kids = as_array_mut(pages_dict.get_mut(b"Kids").map_err(|e| lopdf_err("/Kids missing", e))?)?;
        kids.push(PdfObject::Reference(new_page));
        let count = pages_dict.get(b"Count").and_then(PdfObject::as_i64).unwrap_or(0);
        pages_dict.set("Count", count + 1);
        Ok(())
    }

    /// `writer.add_metadata(infos)`: keys keep their pypdf `/Name` shape and
    /// land in the `/Info` dictionary of the trailer.
    pub fn add_metadata(&mut self, infos: &[(&str, &str)]) -> OdooResult<()> {
        let info_id = match self.document.trailer.get(b"Info").and_then(PdfObject::as_reference) {
            Ok(id) => id,
            Err(_) => {
                let id = self.document.add_object(PdfDictionary::new());
                self.document.trailer.set("Info", PdfObject::Reference(id));
                id
            }
        };
        let info = as_dict_mut(doc_obj_mut(&mut self.document, info_id)?)?;
        for (key, value) in infos {
            info.set(
                key.trim_start_matches('/'),
                PdfObject::string_literal(value.as_bytes().to_vec()),
            );
        }
        Ok(())
    }

    /// `BrandedFileWriter.write_stream()`: stamp the Odoo metadata, then
    /// serialize the document. Returns the full PDF bytes.
    pub fn write_stream(&mut self) -> OdooResult<Vec<u8>> {
        self.add_metadata(&[("/Creator", "Odoo"), ("/Producer", "Odoo")])?;
        let mut out = Vec::new();
        self.document
            .save_to(&mut out)
            .map_err(|e| OdooError::internal(format!("could not serialize the PDF: {e}")))?;
        Ok(out)
    }

    /// `writer.set_need_appearances_writer()`: ask viewers to regenerate the
    /// field appearances.
    pub fn set_need_appearances_writer(&mut self) -> OdooResult<()> {
        let catalog_id = self.catalog_id()?;
        let acro_form_id = self.ensure_acro_form(catalog_id)?;
        let acro_form = as_dict_mut(doc_obj_mut(&mut self.document, acro_form_id)?)?;
        acro_form.set("NeedAppearances", true);
        Ok(())
    }

    /// Make sure the catalog carries an `/AcroForm` dictionary and return its
    /// object id. A direct (non-indirect) AcroForm is copied into its own
    /// object, since lopdf mutations go through object ids.
    pub(crate) fn ensure_acro_form(&mut self, catalog_id: ObjectId) -> OdooResult<ObjectId> {
        let existing = doc_dict(&self.document, catalog_id)?
            .get(b"AcroForm")
            .ok()
            .and_then(|acro| acro.as_reference().ok());
        if let Some(id) = existing {
            return Ok(id);
        }
        let direct = doc_dict(&self.document, catalog_id)?
            .get(b"AcroForm")
            .ok()
            .and_then(|acro| acro.as_dict().ok())
            .map(|dict| dict.clone());
        let id = match direct {
            Some(dict) => self.document.add_object(dict),
            None => self.document.add_object(PdfDictionary::new()),
        };
        as_dict_mut(doc_obj_mut(&mut self.document, catalog_id)?)?.set("AcroForm", PdfObject::Reference(id));
        Ok(id)
    }

    /// pypdf's `writer.update_page_form_field_values(page, fields)`.
    ///
    /// `form_fields` maps fully qualified field names to their new text value.
    /// The `/V` entries are written; generating the matching appearance streams
    /// needs the reportlab-style text renderer and is not ported yet.
    pub fn update_page_form_field_values(
        &mut self,
        page: ObjectId,
        form_fields: &indexmap::IndexMap<String, String>,
    ) -> OdooResult<()> {
        let annots: Vec<ObjectId> = {
            let page_dict = doc_dict(&self.document, page)?;
            let annots = page_dict
                .get_deref(b"Annots", &self.document)
                .and_then(PdfObject::as_array)
                .map_err(|e| lopdf_err(format!("page {} {} has no /Annots", page.0, page.1), e))?;
            annots.iter().filter_map(|annot| annot.as_reference().ok()).collect()
        };
        for annot_id in annots {
            let fq_name = self.qualified_field_name(annot_id)?;
            if !form_fields.contains_key(&fq_name) {
                continue;
            }
            // The value goes on the field: either the widget itself or its
            // /Parent when the field is split into kid annotations.
            let field_id = {
                let annot = doc_dict(&self.document, annot_id)?;
                annot
                    .get(b"Parent")
                    .and_then(PdfObject::as_reference)
                    .unwrap_or(annot_id)
            };
            let value = form_fields.get(&fq_name).cloned().unwrap_or_default();
            let field = as_dict_mut(doc_obj_mut(&mut self.document, field_id)?)?;
            field.set("V", text_string(&value));
        }

        // pypdf also regenerates the widget appearance streams with reportlab;
        // there is no Rust text renderer for that yet.
        todo!(
            "TODO(port): __init__.py:170 update_page_form_field_values generates the widget \
             appearance streams with reportlab; no Rust text renderer is available yet"
        );
    }

    /// pypdf's `_get_qualified_field_name`: `/TM`, else the `/T` chain through
    /// the `/Parent` fields.
    pub(crate) fn qualified_field_name(&self, annot_id: ObjectId) -> OdooResult<String> {
        let mut parts: Vec<String> = Vec::new();
        let mut current = Some(annot_id);
        while let Some(id) = current {
            let dict = doc_dict(&self.document, id)?;
            if let Ok(tm) = dict.get(b"TM").and_then(PdfObject::as_str) {
                // A partially qualified name wins outright (pypdf behaviour).
                return Ok(String::from_utf8_lossy(tm).into_owned());
            }
            if let Ok(t) = dict.get(b"T").and_then(PdfObject::as_str) {
                parts.push(String::from_utf8_lossy(t).into_owned());
            }
            current = dict.get(b"Parent").and_then(PdfObject::as_reference).ok();
        }
        parts.reverse();
        Ok(parts.join("."))
    }

    // ------------------------------------------------------
    // OdooPdfFileWriter
    // ------------------------------------------------------

    /// `OdooPdfFileWriter.format_subtype(subtype)`.
    ///
    /// The subtype should take the form of "/xxx#2Fxxx". E.g. for "text/xml":
    /// "/text#2Fxml". `None` means "no usable subtype" (Python returns `''`).
    pub fn format_subtype(subtype: Option<&str>) -> Option<String> {
        let subtype = subtype?;
        if subtype.is_empty() {
            return Some(String::new());
        }
        if REGEX_SUBTYPE_UNFORMATED.is_match(subtype) {
            return Some(format!("/{subtype}"));
        }
        if REGEX_SUBTYPE_FORMATED.is_match(subtype) {
            return Some(subtype.to_string());
        }
        log::warn!(
            target: _LOGGER_NAME,
            "Attempt to add an attachment with the incorrect subtype '{}'. The subtype will be ignored.",
            subtype
        );
        None
    }

    /// `OdooPdfFileWriter.add_attachment(name, data, subtype, afrelationship)`.
    ///
    /// Add an attachment to the pdf. Supports adding multiple attachments,
    /// while respecting PDF/A rules.
    pub fn add_attachment(
        &mut self,
        name: &str,
        data: &[u8],
        subtype: Option<&str>,
        afrelationship: &str,
    ) -> OdooResult<()> {
        // NOTE: Currently AFRelationship can only be '/Alternative' as it is coupled to
        // the hardcoded <fx:ConformanceLevel>EXTENDED</fx:ConformanceLevel> in the XMP
        // metadata template (account_invoice_pdfa_3_facturx_metadata). If support for
        // MINIMUM/BASIC-WL is ever added, both afrelationship and ConformanceLevel must
        // change together.

        // Valid AFRelationship values per PDF 2.0 spec (ISO 32000-2, section 7.11.3)
        const VALID_AFRELATIONSHIPS: [&str; 8] = [
            "/Source",
            "/Data",
            "/Alternative",
            "/Supplement",
            "/Unspecified",
            "/EncryptedPayload",
            "/FormData",
            "/Schema",
        ];
        let mut afrelationship = afrelationship.to_string();
        if !VALID_AFRELATIONSHIPS.contains(&afrelationship.as_str()) {
            let mut sorted = VALID_AFRELATIONSHIPS.to_vec();
            sorted.sort_unstable();
            log::warn!(
                target: _LOGGER_NAME,
                "Invalid AFRelationship value '{}', falling back to '/Data'. Valid values are: {}",
                afrelationship,
                sorted.join(", ")
            );
            afrelationship = "/Data".to_string();
        }
        let adapted_subtype = Self::format_subtype(subtype);

        let attachment = self._create_attachment_object(&AttachmentSpec {
            filename: name,
            content: data,
            subtype: adapted_subtype.as_deref(),
            afrelationship: &afrelationship,
            description: None,
        })?;
        let catalog_id = self.catalog_id()?;
        let filename_object = text_string(name);

        // names_tree = /Names /EmbeddedFiles /Names, when the tree exists.
        let names_owner = {
            let catalog = doc_dict(&self.document, catalog_id)?;
            match catalog.get(b"Names").ok() {
                Some(PdfObject::Reference(id)) => {
                    let names_dict = doc_dict(&self.document, *id)?;
                    match names_dict.get(b"EmbeddedFiles").ok() {
                        Some(PdfObject::Reference(embedded_id)) => {
                            let embedded = doc_dict(&self.document, *embedded_id)?;
                            if embedded.has(b"Names") {
                                Some(*embedded_id)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                }
                _ => None,
            }
        };

        if let Some(names_owner) = names_owner {
            // names_array = ...["/EmbeddedFiles"]["/Names"]
            let names_dict = as_dict_mut(doc_obj_mut(&mut self.document, names_owner)?)?;
            let names_array =
                as_array_mut(names_dict.get_mut(b"Names").map_err(|e| lopdf_err("/Names missing", e))?)?;
            names_array.push(filename_object);
            names_array.push(PdfObject::Reference(attachment));
        } else {
            let mut names_array = Vec::new();
            names_array.push(filename_object);
            names_array.push(PdfObject::Reference(attachment));

            let mut embedded_files_names_dictionary = PdfDictionary::new();
            embedded_files_names_dictionary.set("Names", names_array);
            let names_dict_id = self.document.add_object(embedded_files_names_dictionary);

            let mut embedded_files_dictionary = PdfDictionary::new();
            embedded_files_dictionary.set("EmbeddedFiles", PdfObject::Reference(names_dict_id));
            let embedded_files_id = self.document.add_object(embedded_files_dictionary);

            let catalog = as_dict_mut(doc_obj_mut(&mut self.document, catalog_id)?)?;
            catalog.set("Names", PdfObject::Reference(embedded_files_id));
        }

        // /AF: an array referencing the embedded file, from the root catalogue.
        let af_object = doc_dict(&self.document, catalog_id)?.get(b"AF").cloned().ok();
        match af_object {
            Some(PdfObject::Reference(id)) => {
                let attachment_array = as_array_mut(doc_obj_mut(&mut self.document, id)?)?;
                attachment_array.push(PdfObject::Reference(attachment));
            }
            Some(PdfObject::Array(mut array)) => {
                array.push(PdfObject::Reference(attachment));
                as_dict_mut(doc_obj_mut(&mut self.document, catalog_id)?)?.set("AF", array);
            }
            Some(_) => {
                return Err(OdooError::internal("catalog /AF entry is neither an array nor a reference"));
            }
            None => {
                // Create a new object containing an array referencing the embedded file
                // and reference this array in the root catalogue.
                let attachment_array = self.document.add_object(vec![PdfObject::Reference(attachment)]);
                as_dict_mut(doc_obj_mut(&mut self.document, catalog_id)?)?
                    .set("AF", PdfObject::Reference(attachment_array));
            }
        }
        Ok(())
    }

    /// `OdooPdfFileWriter.embed_odoo_attachment(attachment, subtype, afrelationship)`.
    pub fn embed_odoo_attachment(
        &mut self,
        attachment: Option<&dyn PdfAttachment>,
        subtype: Option<&str>,
        afrelationship: &str,
    ) -> OdooResult<()> {
        let attachment = match attachment {
            Some(attachment) => attachment,
            None => {
                return Err(OdooError::internal(
                    "embed_odoo_attachment cannot be called without attachment.",
                ))
            }
        };
        let raw = attachment.raw().ok_or_else(|| {
            OdooError::internal("embed_odoo_attachment cannot be called without attachment.")
        })?;
        let mimetype = attachment.mimetype();
        let subtype = subtype.map(str::to_string).or_else(|| {
            if mimetype.is_empty() {
                None
            } else {
                Some(mimetype.to_string())
            }
        });
        self.add_attachment(&attachment.name(), raw, subtype.as_deref(), afrelationship)
    }

    /// `OdooPdfFileWriter.clone_reader_document_root(reader)`.
    pub fn clone_reader_document_root(&mut self, reader: &PdfReader) -> OdooResult<()> {
        // pypdf lazily clones the reader's root object graph; lopdf documents
        // are owned, so the whole parsed document is taken over.
        self.document = reader.document.clone();
        self.reader = Some(PdfReader {
            document: reader.document.clone(),
            raw: reader.raw.clone(),
        });
        // Try to read the header coming in, and reuse it in our new PDF.
        // This is done in order to allow modifying PDF/A files after creating them
        // (as pypdf does not read it).
        if let Some(header) = reader.raw.get(..9) {
            if header.starts_with(b"%PDF-") {
                if let Ok(version) = std::str::from_utf8(&header[5..]) {
                    let version = version.trim_end();
                    if !version.is_empty() {
                        self.document.version = version.to_string();
                    }
                }
            }
        }
        // pypdf writes a binary comment line after the header: check the PDF/A
        // markers instead.
        self.is_pdfa = Self::_is_pdfa_document(reader);
        // clone_reader_document_root clones reader._ID since pypdf 3.2
        let pdf_id = reader.document.trailer.get(b"ID").cloned().ok();
        self._set_id(pdf_id);
        Ok(())
    }

    /// `OdooPdfFileWriter._is_pdfa_document(reader)`.
    pub fn _is_pdfa_document(reader: &PdfReader) -> bool {
        let doc = &reader.document;
        let root = match doc.catalog() {
            Ok(root) => root,
            Err(_) => return false,
        };
        let has_pdfa_intent = root
            .get(b"OutputIntents")
            .and_then(|intents| doc.dereference(intents))
            .and_then(|(_, intents)| intents.as_array())
            .map(|intents| {
                intents.iter().any(|intent| {
                    doc.dereference(intent)
                        .and_then(|(_, intent)| intent.as_dict())
                        .ok()
                        .and_then(|intent| intent.get(b"S").ok())
                        .and_then(|value| value.as_name().ok())
                        == Some(b"GTS_PDFA1".as_slice())
                })
            })
            .unwrap_or(false);
        if !has_pdfa_intent {
            return false;
        }
        let metadata = root
            .get(b"Metadata")
            .and_then(|metadata| doc.dereference(metadata))
            .map(|(_, metadata)| match metadata {
                PdfObject::Stream(stream) => stream
                    .decompressed_content()
                    .unwrap_or_else(|_| stream.content.clone()),
                _ => Vec::new(),
            })
            .unwrap_or_default();
        !metadata.is_empty() && metadata.windows(b"pdfaid:part".len()).any(|w| w == b"pdfaid:part")
    }

    /// `OdooPdfFileWriter._set_id(pdf_id)`.
    fn _set_id(&mut self, pdf_id: Option<PdfObject>) {
        if let Some(pdf_id) = pdf_id {
            if pdf_id.is_null() {
                return;
            }
            self.document.trailer.set("ID", pdf_id);
        }
    }

    /// `OdooPdfFileWriter.convert_to_pdfa()`.
    ///
    /// Transform the opened PDF file into a PDF/A compliant file.
    pub fn convert_to_pdfa(&mut self) -> OdooResult<()> {
        // Set the PDF version to 1.7 (as PDF/A-3 is based on version 1.7) and make it
        // PDF/A compliant. See
        // https://github.com/veraPDF/veraPDF-validation-profiles/wiki/PDFA-Parts-2-and-3-rules#rule-612-1
        self.document.version = "1.7".to_string();

        // Add a document ID to the trailer. This is only needed when using encryption
        // with regular PDF, but is required when using PDF/A.
        let reader_raw = self
            .reader
            .as_ref()
            .map(|reader| reader.raw.clone())
            .ok_or_else(|| {
                OdooError::internal("convert_to_pdfa needs a reader; call clone_reader_document_root first")
            })?;
        let pdf_id = PdfObject::String(md5::Md5::digest(&reader_raw).to_vec(), StringFormat::Literal);
        // The first string is based on the content at the time of creating the file,
        // while the second is based on the content of the file when it was last
        // updated. When creating a PDF, both are set to the same value.
        self._set_id(Some(PdfObject::Array(vec![pdf_id.clone(), pdf_id])));

        // sRGB output intent (the ICC profile is embedded as an /OutputIntent).
        self.add_output_intent_icc_profile()?;
        // PDF/A needs the glyphs width array embedded in the pdf to be consistent with
        // the ones from the font file (the wkhtmltopdf output is not).
        self.rewrite_font_glyph_widths()?;

        // Every annotation dictionary, except those whose subtype is Popup,
        // must contain the /F key (annotation flags), as required by PDF/A (clause 6.3.2).
        // - Print flag must be 1.
        // - Hidden, Invisible, ToggleNoView and NoView flags must be 0.
        // - For text annotations, NoZoom and NoRotate are recommended to be 1.
        const PDFA_ANNOT_FLAG_INVISIBLE: i64 = 1 << 0;
        const PDFA_ANNOT_FLAG_HIDDEN: i64 = 1 << 1;
        const PDFA_ANNOT_FLAG_PRINT: i64 = 1 << 2;
        const PDFA_ANNOT_FLAG_NOZOOM: i64 = 1 << 3;
        const PDFA_ANNOT_FLAG_NOROTATE: i64 = 1 << 4;
        const PDFA_ANNOT_FLAG_NOVIEW: i64 = 1 << 5;
        const PDFA_ANNOT_FLAG_TOGGLENOVIEW: i64 = 1 << 8;

        let catalog_id = self.catalog_id()?;
        let kids: Vec<PdfObject> = doc_dict(&self.document, catalog_id)?
            .get(b"Pages")
            .ok()
            .and_then(|pages| pages.as_reference().ok())
            .and_then(|pages_id| doc_dict(&self.document, pages_id).ok())
            .and_then(|pages| pages.get(b"Kids").ok())
            .and_then(|kids| kids.as_array().ok())
            .map(|kids| kids.clone())
            .unwrap_or_default();
        let page_ids: Vec<ObjectId> = kids
            .iter()
            .filter_map(|page| page.as_reference().ok())
            .collect();

        for page_id in page_ids {
            let annots: Vec<ObjectId> = {
                let page_dict = doc_dict(&self.document, page_id)?;
                let annots = page_dict.get(b"Annots").cloned().unwrap_or(PdfObject::Array(Vec::new()));
                // annots may be an indirect object
                let annots = self
                    .document
                    .dereference(&annots)
                    .map(|(_, object)| object)
                    .unwrap_or(&annots);
                match annots.as_array() {
                    Ok(array) => array.iter().filter_map(|annot| annot.as_reference().ok()).collect(),
                    Err(_) => Vec::new(),
                }
            };
            for annot_id in annots {
                let subtype = doc_dict(&self.document, annot_id)
                    .ok()
                    .and_then(|annot| annot.get(b"Subtype").ok())
                    .and_then(|value| self.document.dereference(value).ok())
                    .and_then(|(_, value)| value.as_name().ok())
                    .map(<[u8]>::to_vec)
                    .unwrap_or_default();
                if subtype == b"Popup" {
                    continue;
                }
                let annot = as_dict_mut(doc_obj_mut(&mut self.document, annot_id)?)?;
                let mut flags = annot.get(b"F").and_then(PdfObject::as_i64).unwrap_or(0);
                flags |= PDFA_ANNOT_FLAG_PRINT;
                flags &= !(PDFA_ANNOT_FLAG_HIDDEN
                    | PDFA_ANNOT_FLAG_INVISIBLE
                    | PDFA_ANNOT_FLAG_TOGGLENOVIEW
                    | PDFA_ANNOT_FLAG_NOVIEW);
                if subtype == b"Text" {
                    flags |= PDFA_ANNOT_FLAG_NOZOOM | PDFA_ANNOT_FLAG_NOROTATE;
                }
                annot.set("F", flags);
            }
        }

        if let Ok(outlines_id) = doc_dict(&self.document, catalog_id)?
            .get(b"Outlines")
            .and_then(PdfObject::as_reference)
        {
            let outlines = as_dict_mut(doc_obj_mut(&mut self.document, outlines_id)?)?;
            outlines.set("Count", 1i64);
        }

        // [6.7.2.2-1] include a MarkInfo dictionary containing "Marked" with true value
        let mut mark_info = PdfDictionary::new();
        mark_info.set("Marked", true);
        // [6.7.3.3-1] include minimal document structure in the catalog
        let mut struct_tree_root = PdfDictionary::new();
        struct_tree_root.set("Type", "StructTreeRoot");

        let catalog = as_dict_mut(doc_obj_mut(&mut self.document, catalog_id)?)?;
        catalog.set("MarkInfo", mark_info);
        catalog.set("StructTreeRoot", struct_tree_root);

        // Set odoo as producer
        self.add_metadata(&[("/Creator", "Odoo"), ("/Producer", "Odoo")])?;
        self.is_pdfa = true;
        Ok(())
    }

    /// The `/OutputIntents` sRGB entry of `convert_to_pdfa`.
    ///
    /// Python opens `tools/data/files/sRGB2014.icc` through
    /// `odoo.tools.misc.file_open` and embeds it as a FlateDecode stream.
    fn add_output_intent_icc_profile(&mut self) -> OdooResult<()> {
        let _ = &mut self.document;
        todo!(
            "TODO(port): __init__.py:524 convert_to_pdfa embeds tools/data/files/sRGB2014.icc \
             through odoo.tools.misc.file_open (unit tools-a) as an /OutputIntent; needs the \
             ICC data file and its hosting"
        );
    }

    /// The glyph-width rewriting of `convert_to_pdfa`.
    ///
    /// Python reads the embedded TrueType font files with fontTools.ttLib to
    /// rebuild each font's `/W` array.
    fn rewrite_font_glyph_widths(&mut self) -> OdooResult<()> {
        let _ = &mut self.document;
        todo!(
            "TODO(port): __init__.py:559 convert_to_pdfa rewrites the /W glyph width arrays \
             with fontTools.ttLib; needs a TrueType metrics reader"
        );
    }

    /// `OdooPdfFileWriter.add_file_metadata(metadata_content)`.
    ///
    /// Set the XMP metadata of the pdf, wrapping it with the necessary XMP
    /// header/footer. These are required for a PDF/A file to be completely
    /// compliant. Omitting them would result in validation errors.
    pub fn add_file_metadata(&mut self, metadata_content: &[u8]) -> OdooResult<()> {
        // See https://wwwimages2.adobe.com/content/dam/acom/en/devnet/xmp/pdfs/XMP%20SDK%20Release%20cc-2016-08/XMPSpecificationPart1.pdf
        // Page 10/11
        let header = b"<?xpacket begin=\"\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>";
        let footer = b"<?xpacket end=\"w\"?>";
        let mut metadata = Vec::with_capacity(header.len() + metadata_content.len() + footer.len());
        metadata.extend_from_slice(header);
        metadata.extend_from_slice(metadata_content);
        metadata.extend_from_slice(footer);

        let mut dict = PdfDictionary::new();
        dict.set("Type", "Metadata");
        dict.set("Subtype", "XML");
        let file_entry = PdfStream::new(dict, metadata);

        // Add the new metadata to the pdf, then redirect the reference to refer to
        // this new object.
        let metadata_object = self.document.add_object(file_entry);
        let catalog_id = self.catalog_id()?;
        let catalog = as_dict_mut(doc_obj_mut(&mut self.document, catalog_id)?)?;
        catalog.set("Metadata", PdfObject::Reference(metadata_object));
        Ok(())
    }

    /// `OdooPdfFileWriter._create_attachment_object(attachment)`.
    ///
    /// Create a generic object representing an embedded file; returns the
    /// object id of the filespec.
    fn _create_attachment_object(&mut self, attachment: &AttachmentSpec<'_>) -> OdooResult<ObjectId> {
        let mut file_dict = PdfDictionary::new();
        file_dict.set("Type", "EmbeddedFile");
        let mut params = PdfDictionary::new();
        let checksum = md5::Md5::digest(attachment.content);
        params.set(
            "CheckSum",
            PdfObject::string_literal(format!("{:x}", checksum).into_bytes()),
        );
        params.set("ModDate", PdfObject::string_literal(pdf_datetime_now().into_bytes()));
        params.set("Size", attachment.content.len() as i64);
        file_dict.set("Params", params);
        if let Some(subtype) = attachment.subtype {
            if !subtype.is_empty() {
                // lopdf names carry no leading '/': `write_name` escapes the
                // inner slashes ("/text/xml" -> "/text#2Fxml").
                file_dict.set(
                    "Subtype",
                    PdfObject::Name(subtype.trim_start_matches('/').as_bytes().to_vec()),
                );
            }
        }
        let file_entry = PdfStream::new(file_dict, attachment.content.to_vec());
        let file_entry_object = self.document.add_object(file_entry);

        let filename_object = text_string(attachment.filename);
        let mut filespec_object = PdfDictionary::new();
        filespec_object.set(
            "AFRelationship",
            PdfObject::Name(attachment.afrelationship.trim_start_matches('/').as_bytes().to_vec()),
        );
        filespec_object.set("Type", "Filespec");
        filespec_object.set("F", filename_object.clone());
        let mut ef = PdfDictionary::new();
        ef.set("F", PdfObject::Reference(file_entry_object));
        ef.set("UF", PdfObject::Reference(file_entry_object));
        filespec_object.set("EF", ef);
        filespec_object.set("UF", filename_object);
        if let Some(description) = attachment.description {
            filespec_object.set("Desc", text_string(description));
        }
        Ok(self.document.add_object(filespec_object))
    }
}

impl Default for BrandedFileWriter {
    fn default() -> Self {
        Self::new().expect("a fresh PDF writer always builds")
    }
}

/// The dictionary `_create_attachment_object` receives in Python.
struct AttachmentSpec<'a> {
    filename: &'a str,
    content: &'a [u8],
    subtype: Option<&'a str>,
    afrelationship: &'a str,
    description: Option<&'a str>,
}

// ----------------------------------------------------------
// Stand-in for ir.attachment records
// ----------------------------------------------------------

/// The part of an `ir.attachment` record used by `to_pdf_stream` and
/// `extract_page`. The ORM recordset will implement this trait once it exists.
pub trait PdfAttachment {
    /// `attachment.raw`: the raw file bytes, empty when the attachment is empty.
    fn raw(&self) -> Option<&[u8]>;
    /// `attachment._get_pdf_raw()`: bytes known to be a PDF, when available.
    fn pdf_raw(&self) -> Option<Vec<u8>> {
        None
    }
    /// `attachment.mimetype`.
    fn mimetype(&self) -> &str;
    /// `attachment.name`.
    fn name(&self) -> String;
    /// `str(attachment)`, for the log lines.
    fn display(&self) -> String {
        self.name()
    }
}

// ----------------------------------------------------------
// Top-level helpers
// ----------------------------------------------------------

/// Merge a collection of PDF documents in one.
///
/// Note that the attachments are not merged.
///
/// `pdf_data` is a list of PDF datastrings; returns a unique merged PDF
/// datastring.
pub fn merge_pdf(pdf_data: &[&[u8]]) -> OdooResult<Vec<u8>> {
    let mut writer = BrandedFileWriter::new()?;
    for document in pdf_data {
        let reader = PdfReader::new(document)?;
        writer.append_pages_from_reader(&reader)?;
    }
    writer.write_stream()
}

/// Fill in the form fields of a PDF.
///
/// * `writer`: a [`BrandedFileWriter`]
/// * `form_fields`: a dictionary of form fields to update in the PDF
///
/// Returns a filled PDF datastring.
pub fn fill_form_fields_pdf(
    writer: &mut BrandedFileWriter,
    form_fields: &indexmap::IndexMap<String, String>,
) -> OdooResult<Vec<u8>> {
    writer.set_need_appearances_writer()?;

    // The pypdf >= 3.13 branch of the Python code makes sure /Fields and /DR
    // exist on the AcroForm before updating the values.
    let catalog_id = writer.catalog_id()?;
    let acro_form_id = writer.ensure_acro_form(catalog_id)?;
    {
        let acro_form = as_dict_mut(doc_obj_mut(&mut writer.document, acro_form_id)?)?;
        if !acro_form.has(b"Fields") {
            acro_form.set("Fields", Vec::<PdfObject>::new());
        }
        if !acro_form.has(b"DR") {
            acro_form.set("DR", PdfDictionary::new());
        }
    }

    let page_ids = writer.pages();
    for page in page_ids {
        // Avoid a useless warning on pages without fields
        let has_annots = doc_dict(&writer.document, page)
            .ok()
            .and_then(|page_dict| page_dict.get_deref(b"Annots", &writer.document).ok())
            .map(|annots| !annots.is_null())
            .unwrap_or(false);
        if !has_annots {
            log::info!(target: _LOGGER_NAME, "No fields to update in this page");
            continue;
        }
        writer.update_page_form_field_values(page, form_fields)?;
    }
    writer.write_stream()
}

/// Rotate clockwise PDF (90 degrees) into a new PDF.
///
/// Note that the attachments are not copied.
///
/// `pdf` is a PDF to rotate; returns a PDF rotated.
pub fn rotate_pdf(pdf: &[u8]) -> OdooResult<Vec<u8>> {
    let mut writer = BrandedFileWriter::new()?;
    let reader = PdfReader::new(pdf)?;
    for page_id in reader.pages() {
        let rotated = copy_object(&reader.document, &mut writer.document, page_id, &mut HashMap::new(), 0)?;
        // page.rotate(90): (current + angle) % 360
        let rotate = {
            let page_dict = doc_dict(&writer.document, rotated)?;
            let current = page_dict.get(b"Rotate").and_then(PdfObject::as_i64).unwrap_or(0);
            (current + 90) % 360
        };
        let pages_tree = writer.pages_tree_id();
        {
            let page_dict = as_dict_mut(doc_obj_mut(&mut writer.document, rotated)?)?;
            page_dict.set("Parent", PdfObject::Reference(pages_tree));
            page_dict.set("Rotate", rotate);
        }
        writer.push_page(rotated)?;
    }
    writer.write_stream()
}

/// `to_pdf_stream(attachment)`: the bytes of the attachment as a PDF.
pub fn to_pdf_stream(attachment: &dyn PdfAttachment) -> Option<Vec<u8>> {
    let raw = attachment.raw()?;
    if raw.is_empty() {
        log::warn!(target: _LOGGER_NAME, "{} has no raw data.", attachment.display());
        return None;
    }

    if let Some(attachment_raw) = attachment.pdf_raw() {
        return Some(attachment_raw);
    }
    if attachment.mimetype().starts_with("image") {
        // Image.open(stream).convert("RGB").save(output_stream, format="pdf")
        todo!(
            "TODO(port): __init__.py:200 to_pdf_stream converts image attachments to PDF with PIL; \
             needs the image tooling (unit porting odoo/tools/image.py)"
        );
    }
    log::warn!(
        target: _LOGGER_NAME,
        "mimetype ({}) not recognized for {}",
        attachment.mimetype(),
        attachment.display()
    );
    None
}

/// `extract_page(attachment, num_page)`: extract a specific page from an
/// attachment pdf.
pub fn extract_page(attachment: &dyn PdfAttachment, num_page: usize) -> OdooResult<Option<Vec<u8>>> {
    let pdf_stream = match to_pdf_stream(attachment) {
        Some(stream) => stream,
        None => return Ok(None),
    };
    let pdf = PdfReader::new(&pdf_stream)?;
    let mut pdf_writer = BrandedFileWriter::new()?;
    let pages = pdf.pages();
    let page_id = *pages.get(num_page).ok_or_else(|| {
        OdooError::internal(format!("page index {num_page} is out of range ({} pages)", pages.len()))
    })?;
    pdf_writer.add_page(&pdf, page_id)?;
    Ok(Some(pdf_writer.write_stream()?))
}

/// `add_banner(pdf_stream, text, logo, thickness)`.
///
/// Add a banner on a PDF in the upper right corner, with Odoo's logo
/// (optionally).
///
/// * `pdf_stream`: the PDF where the banner will be applied.
/// * `text`: the text to be displayed.
/// * `logo`: whether to display Odoo's logo in the banner.
/// * `thickness`: the thickness of the banner in pixels (default: 2cm).
///
/// Returns the modified PDF.
pub fn add_banner(pdf_stream: &[u8], text: &str, logo: bool, thickness: Option<f64>) -> OdooResult<Vec<u8>> {
    let thickness = thickness.unwrap_or(2.0 * CM);
    let old_pdf = PdfReader::new(pdf_stream)?;
    let packet = draw_banner_overlay(text, logo, thickness)?;

    // Merge the old pages with the watermark
    let watermark_pdf = PdfReader::new(&packet)?;
    let mut new_pdf = BrandedFileWriter::new()?;
    for (old_page, wm_page) in old_pdf.pages().into_iter().zip(watermark_pdf.pages()) {
        new_pdf.add_page(&old_pdf, old_page)?;
        let new_page = new_pdf
            .pages()
            .pop()
            .ok_or_else(|| OdooError::internal("the page just added is missing"))?;
        // Remove annotations (if any), to prevent errors in PyPDF2
        let page_dict = as_dict_mut(doc_obj_mut(&mut new_pdf.document, new_page)?)?;
        page_dict.remove(b"Annots");
        // new_page.merge_page(wm_page): append the watermark drawing and merge
        // the resources.
        merge_page(&mut new_pdf.document, new_page, &watermark_pdf.document, wm_page)?;
        // new_page.compress_content_streams()
        compress_page_content_streams(&mut new_pdf.document, new_page)?;
    }

    // Write the new pdf into a new output stream
    new_pdf.write_stream()
}

/// The reportlab overlay of `add_banner` (one page per source page).
fn draw_banner_overlay(_text: &str, _logo: bool, _thickness: f64) -> OdooResult<Vec<u8>> {
    todo!(
        "TODO(port): __init__.py:238 add_banner draws the banner with a reportlab canvas \
         (rotated banner path, right-aligned text, optional logo loaded with \
         tools.misc.file_open 'base/static/img/main_partner-image.png'); needs a \
         text/graphics-to-PDF renderer"
    );
}

/// pypdf's `page.merge_page(page2)`: append the drawing of `src_page` to
/// `dst_page` and merge the resources.
fn merge_page(
    dst_doc: &mut Document,
    dst_page: ObjectId,
    src_doc: &Document,
    src_page: ObjectId,
) -> OdooResult<()> {
    let src_content = src_doc
        .get_page_content(src_page)
        .map_err(|e| OdooError::internal(format!("could not read the overlay content: {e}")))?;
    let dst_content = dst_doc.get_page_content(dst_page).unwrap_or_default();

    // The overlay drawing is isolated in its own graphics state (q ... Q).
    let mut content = dst_content;
    content.extend_from_slice(b"\nq\n");
    content.extend_from_slice(&src_content);
    content.extend_from_slice(b"\nQ\n");
    let content_stream = PdfStream::new(PdfDictionary::new(), content);
    let content_id = dst_doc.add_object(content_stream);
    as_dict_mut(doc_obj_mut(dst_doc, dst_page)?)?.set("Contents", PdfObject::Reference(content_id));

    // Merge the /Resources dictionaries.
    let src_resources = src_doc
        .get_page_resources(src_page)
        .ok()
        .and_then(|(resources, _)| resources.map(|resources| resources.clone()))
        .unwrap_or_default();
    let dst_resources_id = doc_dict(dst_doc, dst_page)?
        .get(b"Resources")
        .ok()
        .and_then(|resources| resources.as_reference().ok());
    match dst_resources_id {
        Some(resources_id) => {
            let resources = as_dict_mut(doc_obj_mut(dst_doc, resources_id)?)?;
            resources.extend(&src_resources);
        }
        None => {
            let mut resources = PdfDictionary::new();
            resources.extend(&src_resources);
            let page_dict = as_dict_mut(doc_obj_mut(dst_doc, dst_page)?)?;
            match page_dict.get_mut(b"Resources") {
                Ok(PdfObject::Dictionary(existing)) => existing.extend(&resources),
                _ => page_dict.set("Resources", resources),
            }
        }
    }
    Ok(())
}

/// pypdf's `page.compress_content_streams()`: Flate-compress the page content
/// streams that are not compressed yet.
fn compress_page_content_streams(doc: &mut Document, page: ObjectId) -> OdooResult<()> {
    for content_id in doc.get_page_contents(page) {
        let stream = match doc_obj_mut(doc, content_id)?.as_stream_mut() {
            Ok(stream) => stream,
            Err(_) => continue,
        };
        if let Err(e) = stream.compress() {
            return Err(OdooError::internal(format!(
                "could not compress the content stream {} {}: {e}",
                content_id.0, content_id.1
            )));
        }
    }
    Ok(())
}

/// `reshape_text(text)`.
///
/// Display the text based on its first character unicode name to choose
/// Right-to-left or Left-to-right. This is just a hotfix to make things work;
/// in the future the clean way would be to use the arabic-reshaper and
/// python3-bidi libraries.
///
/// Here we want to check the text is in a right-to-left language and if then,
/// flip before returning it. The bidirectional type of a character tells us:
/// 'L' for Left-to-Right, 'R' or 'AL' for Right-to-Left (see
/// https://www.unicode.org/reports/tr9/#Bidirectional_Character_Types). So we
/// have to check if the first character of the text is of type 'R' or 'AL',
/// and that no character in the rest of the text is of type 'L'. Based on that
/// we have a fully Right-to-Left language, and flip the text before returning
/// it.
pub fn reshape_text(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let maybe_rtl_letter = text.trim_start().chars().next().unwrap_or(' ');
    // Python `text[1:]`: everything after the first character of the original text.
    let maybe_ltr_text = match text.char_indices().nth(1) {
        Some((index, _)) => &text[index..],
        None => "",
    };
    let first_letter_is_rtl = matches!(bidirectional(maybe_rtl_letter), "AL" | "R");
    let no_letter_is_ltr = !maybe_ltr_text.chars().any(|letter| bidirectional(letter) == "L");
    if first_letter_is_rtl && no_letter_is_ltr {
        let text = arabic_reshape(text);
        let text: String = text.chars().rev().collect();
        // Numbers are written left-to-right even inside right-to-left text,
        // so restore the original order of their digits after the flip.
        let text = RTL_DIGITS_RE
            .replace_all(&text, |caps: &regex::Captures| caps[0].chars().rev().collect::<String>())
            .into_owned();
        // Brackets are mirrored in right-to-left text.
        let text: String = text
            .chars()
            .map(|letter| MIRRORED_BRACKETS.get(&letter).copied().unwrap_or(letter))
            .collect();
        return text;
    }
    text.to_string()
}

/// `odoo.tools.arabic_reshaper.reshape` (another porting unit).
fn arabic_reshape(text: &str) -> String {
    let _ = text;
    todo!(
        "TODO(port): __init__.py:317 reshape_text uses odoo.tools.arabic_reshaper.reshape \
         (unit porting tools/arabic_reshaper, outside tools-h)"
    );
}

/// `str.maketrans('()[]{}<>«»', ')(][}{><»«')`.
static MIRRORED_BRACKETS: Lazy<HashMap<char, char>> =
    Lazy::new(|| "()[]{}<>«»".chars().zip(")(][}{><»«".chars()).collect());

/// `unicodedata.bidirectional`, restricted to what `reshape_text` needs.
///
/// Only the strong types are distinguished: `"AL"` (Arabic Letter), `"R"`
/// (Right-to-Left) and `"L"` (Left-to-Right). Everything else (numbers,
/// punctuation, marks, ...) returns `"Other"`. The Arabic and Hebrew blocks are
/// table-driven; alphabetic characters outside them are treated as `"L"`,
/// everything else as `"Other"` (digits are `"EN"`, not `"L"`, in Unicode, and
/// this approximation keeps that property).
fn bidirectional(letter: char) -> &'static str {
    let cp = letter as u32;
    // Bidi_Class=Arabic_Letter blocks (approximation of the derived property).
    const ARABIC_LETTER: [(u32, u32); 14] = [
        (0x0600, 0x0605),
        (0x0608, 0x0608),
        (0x060B, 0x060B),
        (0x060D, 0x061A),
        (0x061E, 0x061E),
        (0x0620, 0x063F),
        (0x0641, 0x064A),
        (0x0656, 0x066F),
        (0x0671, 0x06D5),
        (0x06FA, 0x070D),
        (0x0710, 0x0710),
        (0x0712, 0x072F),
        (0x0750, 0x07B1),
        (0x08A0, 0x08FF),
    ];
    // Bidi_Class=Right_To_Left blocks (Hebrew, Samaritan, Mandaic, Syriac...).
    const RIGHT_TO_LEFT: [(u32, u32); 6] = [
        (0x0590, 0x05CF),
        (0x05D0, 0x05EA),
        (0x05EF, 0x05F4),
        (0x0711, 0x0711),
        (0x0730, 0x074F),
        (0x07C0, 0x07C0),
    ];
    if ARABIC_LETTER.iter().any(|(lo, hi)| cp >= *lo && cp <= *hi) {
        return "AL";
    }
    // Hebrew presentation forms and Arabic presentation forms.
    if (0xFB1D..=0xFB4F).contains(&cp) {
        return "R";
    }
    if (0xFE70..=0xFEFF).contains(&cp) {
        return "AL";
    }
    if RIGHT_TO_LEFT.iter().any(|(lo, hi)| cp >= *lo && cp <= *hi) {
        return "R";
    }
    if letter.is_alphabetic() {
        return "L";
    }
    "Other"
}

// ----------------------------------------------------------
// Object-graph copying (pypdf's page cloning)
// ----------------------------------------------------------

/// Deep-copy the object `id` from `src` into `dst`, remapping every indirect
/// reference. `/Parent` entries are skipped: copied pages get the writer's own
/// pages tree. Objects shared between pages (fonts, resources) are copied once.
pub(crate) fn copy_object(
    src: &Document,
    dst: &mut Document,
    id: ObjectId,
    memo: &mut HashMap<ObjectId, ObjectId>,
    depth: usize,
) -> OdooResult<ObjectId> {
    if depth > COPY_DEPTH_LIMIT {
        return Err(OdooError::internal("PDF object graph is too deep to copy"));
    }
    if let Some(&new_id) = memo.get(&id) {
        return Ok(new_id);
    }
    let object = src
        .objects
        .get(&id)
        .ok_or_else(|| OdooError::internal(format!("object {} {} not found while copying", id.0, id.1)))?;
    // Reserve the destination id first so reference cycles terminate.
    let new_id = dst.new_object_id();
    memo.insert(id, new_id);
    let copied = copy_value(src, dst, object, memo, depth + 1)?;
    dst.set_object(new_id, copied);
    Ok(new_id)
}

fn copy_value(
    src: &Document,
    dst: &mut Document,
    object: &PdfObject,
    memo: &mut HashMap<ObjectId, ObjectId>,
    depth: usize,
) -> OdooResult<PdfObject> {
    match object {
        PdfObject::Reference(id) => Ok(PdfObject::Reference(copy_object(src, dst, *id, memo, depth)?)),
        PdfObject::Array(array) => Ok(PdfObject::Array(
            array
                .iter()
                .map(|item| copy_value(src, dst, item, memo, depth))
                .collect::<OdooResult<Vec<_>>>()?,
        )),
        PdfObject::Dictionary(dict) => {
            let mut copy = PdfDictionary::new();
            for (key, value) in dict {
                if key.as_slice() == b"Parent" {
                    continue;
                }
                copy.set(key.clone(), copy_value(src, dst, value, memo, depth)?);
            }
            Ok(PdfObject::Dictionary(copy))
        }
        PdfObject::Stream(stream) => {
            let mut copy = PdfDictionary::new();
            for (key, value) in &stream.dict {
                if key.as_slice() == b"Parent" {
                    continue;
                }
                copy.set(key.clone(), copy_value(src, dst, value, memo, depth)?);
            }
            Ok(PdfObject::Stream(PdfStream {
                dict: copy,
                content: stream.content.clone(),
                allows_compression: stream.allows_compression,
                start_position: None,
            }))
        }
        other => Ok(other.clone()),
    }
}

// ----------------------------------------------------------
// Tests
// ----------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a small in-memory PDF with `page_count` pages.
    fn simple_pdf(page_count: usize) -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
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
                "MediaBox" => vec![0i64.into(), 0i64.into(), 612i64.into(), 792i64.into()],
                "Resources" => PdfDictionary::new()
            });
            let kids = as_array_mut(
                doc.get_object_mut(pages_id)
                    .and_then(|object| object.as_dict_mut())
                    .and_then(|dict| dict.get_mut(b"Kids"))
                    .unwrap(),
            )
            .unwrap();
            kids.push(PdfObject::Reference(page_id));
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

    struct BytesAttachment {
        data: Vec<u8>,
        mimetype: String,
        name: String,
    }

    impl BytesAttachment {
        fn pdf(data: Vec<u8>) -> Self {
            Self {
                data,
                mimetype: "application/pdf".to_string(),
                name: "test.pdf".to_string(),
            }
        }
    }

    impl PdfAttachment for BytesAttachment {
        fn raw(&self) -> Option<&[u8]> {
            Some(&self.data)
        }
        fn pdf_raw(&self) -> Option<Vec<u8>> {
            // like `ir.attachment._get_pdf_raw()` for a PDF attachment
            Some(self.data.clone())
        }
        fn mimetype(&self) -> &str {
            &self.mimetype
        }
        fn name(&self) -> String {
            self.name.clone()
        }
        fn display(&self) -> String {
            self.name.clone()
        }
    }

    #[test]
    fn merge_pdf_concatenates_pages() {
        let first = simple_pdf(1);
        let second = simple_pdf(2);
        let merged = merge_pdf(&[&first, &second]).unwrap();
        let reader = PdfReader::new(&merged).unwrap();
        assert_eq!(reader.page_count(), 3);
        // The Odoo branding is stamped on every write (lopdf writes name and
        // string without a separating space).
        assert!(find_subslice(&merged, b"/Producer(Odoo)").is_some());
    }

    #[test]
    fn merge_pdf_single_document_is_round_trippable() {
        let source = simple_pdf(2);
        let merged = merge_pdf(&[&source]).unwrap();
        let reader = PdfReader::new(&merged).unwrap();
        assert_eq!(reader.page_count(), 2);
        // The copied page keeps its content.
        let page_id = reader.pages()[0];
        let content = reader.document.get_page_content(page_id).unwrap();
        assert!(find_subslice(&content, b"Page 0").is_some());
    }

    #[test]
    fn rotate_pdf_sets_rotate_90() {
        let source = simple_pdf(2);
        let rotated = rotate_pdf(&source).unwrap();
        let reader = PdfReader::new(&rotated).unwrap();
        assert_eq!(reader.page_count(), 2);
        for page_id in reader.pages() {
            let page = doc_dict(&reader.document, page_id).unwrap();
            assert_eq!(page.get(b"Rotate").and_then(PdfObject::as_i64).ok(), Some(90));
        }
    }

    #[test]
    fn rotate_pdf_accumulates() {
        let once = rotate_pdf(&simple_pdf(1)).unwrap();
        let twice = rotate_pdf(&once).unwrap();
        let reader = PdfReader::new(&twice).unwrap();
        let page = doc_dict(&reader.document, reader.pages()[0]).unwrap();
        assert_eq!(page.get(b"Rotate").and_then(PdfObject::as_i64).ok(), Some(180));
    }

    #[test]
    fn extract_page_takes_the_requested_page() {
        let attachment = BytesAttachment::pdf(simple_pdf(3));
        let page = extract_page(&attachment, 1).unwrap().unwrap();
        let reader = PdfReader::new(&page).unwrap();
        assert_eq!(reader.page_count(), 1);
        let content = reader.document.get_page_content(reader.pages()[0]).unwrap();
        assert!(find_subslice(&content, b"Page 1").is_some());
    }

    #[test]
    fn extract_page_out_of_range_is_an_error() {
        let attachment = BytesAttachment::pdf(simple_pdf(1));
        assert!(extract_page(&attachment, 5).is_err());
    }

    #[test]
    fn to_pdf_stream_prefers_pdf_raw() {
        struct WithPdfRaw(Vec<u8>);
        impl PdfAttachment for WithPdfRaw {
            fn raw(&self) -> Option<&[u8]> {
                Some(b"raw-but-not-used")
            }
            fn pdf_raw(&self) -> Option<Vec<u8>> {
                Some(self.0.clone())
            }
            fn mimetype(&self) -> &str {
                "application/pdf"
            }
            fn name(&self) -> String {
                "a".to_string()
            }
        }
        let attachment = WithPdfRaw(b"the-pdf".to_vec());
        assert_eq!(to_pdf_stream(&attachment), Some(b"the-pdf".to_vec()));
    }

    #[test]
    fn to_pdf_stream_without_raw_is_none() {
        struct Empty;
        impl PdfAttachment for Empty {
            fn raw(&self) -> Option<&[u8]> {
                None
            }
            fn mimetype(&self) -> &str {
                "application/pdf"
            }
            fn name(&self) -> String {
                "e".to_string()
            }
        }
        assert!(to_pdf_stream(&Empty).is_none());
    }

    #[test]
    fn reader_get_attachments_walks_the_names_tree() {
        let mut doc = Document::with_version("1.4");
        doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
        let pages_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Pages", "Kids" => Vec::<PdfObject>::new(), "Count" => 0i64
        });
        let catalog_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Catalog", "Pages" => pages_id
        });

        let file_stream = PdfStream::new(PdfDictionary::new(), b"invoice data".to_vec());
        let file_id = doc.add_object(file_stream);
        let mut filespec = PdfDictionary::new();
        filespec.set("Type", "Filespec");
        filespec.set("F", PdfObject::string_literal("a.txt".as_bytes().to_vec()));
        let mut ef = PdfDictionary::new();
        ef.set("F", PdfObject::Reference(file_id));
        ef.set("UF", PdfObject::Reference(file_id));
        filespec.set("EF", ef);
        let filespec_id = doc.add_object(filespec);

        let mut names = Vec::new();
        names.push(PdfObject::string_literal("a.txt".as_bytes().to_vec()));
        names.push(PdfObject::Reference(filespec_id));
        let mut embedded_files_names = PdfDictionary::new();
        embedded_files_names.set("Names", names);
        let names_id = doc.add_object(embedded_files_names);
        let mut embedded_files = PdfDictionary::new();
        embedded_files.set("EmbeddedFiles", PdfObject::Reference(names_id));
        let embedded_id = doc.add_object(embedded_files);
        as_dict_mut(doc_obj_mut(&mut doc, catalog_id).unwrap())
            .unwrap()
            .set("Names", PdfObject::Reference(embedded_id));

        doc.trailer.set("Root", PdfObject::Reference(catalog_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();

        let reader = PdfReader::new(&out).unwrap();
        let attachments = reader.get_attachments();
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].0, "a.txt");
        assert_eq!(attachments[0].1, b"invoice data");
    }

    #[test]
    fn writer_add_attachment_round_trip() {
        let mut writer = BrandedFileWriter::new().unwrap();
        writer
            .add_attachment("a.txt", b"hello", Some("text/plain"), "/Data")
            .unwrap();
        let bytes = writer.write_stream().unwrap();
        let reader = PdfReader::new(&bytes).unwrap();
        let attachments = reader.get_attachments();
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].0, "a.txt");
        assert_eq!(attachments[0].1, b"hello");

        // A second attachment extends the existing /Names tree and /AF array.
        let mut writer = BrandedFileWriter::new().unwrap();
        writer
            .add_attachment("a.txt", b"hello", Some("text/plain"), "/Data")
            .unwrap();
        writer
            .add_attachment("b.xml", b"<x/>", Some("text/xml"), "/Alternative")
            .unwrap();
        let bytes = writer.write_stream().unwrap();
        let reader = PdfReader::new(&bytes).unwrap();
        let attachments = reader.get_attachments();
        assert_eq!(attachments.len(), 2);
        assert_eq!(attachments[1].0, "b.xml");
    }

    #[test]
    fn format_subtype_shapes_the_mime_type() {
        // The "#" escaping of the "/" happens at name-serialization time
        // (pypdf's NameObject.renumber_table / lopdf's write_name).
        assert_eq!(
            BrandedFileWriter::format_subtype(Some("text/xml")),
            Some("/text/xml".to_string())
        );
        assert_eq!(
            BrandedFileWriter::format_subtype(Some("/text#2Fxml")),
            Some("/text#2Fxml".to_string())
        );
        assert_eq!(BrandedFileWriter::format_subtype(Some("not a subtype")), None);
        assert_eq!(BrandedFileWriter::format_subtype(None), None);
        assert_eq!(BrandedFileWriter::format_subtype(Some("")), Some(String::new()));
    }

    #[test]
    fn subtype_names_are_escaped_like_pypdf_names() {
        // add_attachment with "text/xml" writes the /Subtype as "/text#2Fxml".
        let mut writer = BrandedFileWriter::new().unwrap();
        writer
            .add_attachment("a.xml", b"<x/>", Some("text/xml"), "/Data")
            .unwrap();
        let bytes = writer.write_stream().unwrap();
        assert!(find_subslice(&bytes, b"/Subtype/text#2Fxml").is_some());
    }

    #[test]
    fn clone_reader_document_root_copies_the_document() {
        let source = simple_pdf(2);
        let reader = PdfReader::new(&source).unwrap();
        let mut writer = BrandedFileWriter::new().unwrap();
        writer.clone_reader_document_root(&reader).unwrap();
        assert_eq!(writer.pages().len(), 2);
        assert_eq!(writer.document.version, "1.4");
        assert!(!writer.is_pdfa);
        let bytes = writer.write_stream().unwrap();
        let reloaded = PdfReader::new(&bytes).unwrap();
        assert_eq!(reloaded.page_count(), 2);
    }

    #[test]
    fn writer_set_need_appearances() {
        let mut writer = BrandedFileWriter::new().unwrap();
        writer.set_need_appearances_writer().unwrap();
        let catalog = writer.document.catalog().unwrap();
        let acro_form = catalog.get_deref(b"AcroForm", &writer.document).unwrap();
        let acro_form = acro_form.as_dict().unwrap();
        assert_eq!(acro_form.get(b"NeedAppearances").and_then(PdfObject::as_bool).ok(), Some(true));
    }

    #[test]
    fn reshape_text_leaves_ltr_and_empty_alone() {
        assert_eq!(reshape_text(""), "");
        assert_eq!(reshape_text("hello"), "hello");
        assert_eq!(reshape_text("hello 42"), "hello 42");
    }

    #[test]
    fn reshape_text_detects_rtl_first_letter() {
        // The Arabic reshaping dependency is not ported (see the todo!()), so only
        // the detection half is observable here: Latin text after an RTL letter
        // would hit the todo. A string with an LTR letter after the RTL first
        // letter stays untouched (no full RTL document).
        assert_eq!(reshape_text("\u{05D0}hello LTR"), "\u{05D0}hello LTR");
    }

    #[test]
    fn bidirectional_types() {
        assert_eq!(bidirectional('\u{0627}'), "AL"); // ALEF
        assert_eq!(bidirectional('\u{05D0}'), "R"); // HEBREW ALEF
        assert_eq!(bidirectional('a'), "L");
        assert_eq!(bidirectional('5'), "Other"); // EN in Unicode, never 'L'
        assert_eq!(bidirectional(' '), "Other");
    }

    fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|window| window == needle)
    }
}
