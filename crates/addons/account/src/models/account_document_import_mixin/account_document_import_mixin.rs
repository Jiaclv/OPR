//! Port of `odoo/addons/account/models/account_document_import_mixin.py`
//! (unit account-mdl-account_document_import_mixin).
//!
//! The module-level helpers (`_can_commit`, `rollbackable_transaction`,
//! `split_etree_on_tag`, `extract_pdf_embedded_files`) and the
//! `account.document.import.mixin` abstract model.
//!
//! The `file_data` dicts of the import framework are dicts of anything: they
//! carry `ir.attachment` recordsets, a parsed XML tree and the decoder_info
//! dict with a decoder *function*. `Value` can hold none of those, so the
//! port carries them in the [`FileData`] struct; the `file_data_*_value`
//! functions encode/decode it for the dynamic calls (`recs.call`) through
//! which the overridable methods run — recordsets travel as their ids and a
//! tree as its serialized XML (contract §13/§14). The `decoder` function of
//! `decoder_info` cannot travel at all: on the wire a computed decoder_info
//! keeps only its `priority`, and the callee recomputes the decoder through
//! `_get_edi_decoder` when needed.

use std::future::Future;
use std::pin::Pin;

use odoo::logging::Logger;
use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;
use odoo_tools::binary::{BinaryBytes, BinaryValue};
use odoo_tools::mimetypes::guess_mimetype;
use odoo_tools::misc::{groupby, html_escape};
use odoo_tools::pdf::PdfReader;
use odoo_tools::xml_utils::tree::{XmlTree, XmlNode};

/// `_logger = logging.getLogger(__name__)`.
fn logger() -> Logger {
    Logger::new("odoo.addons.account.models.account_document_import_mixin")
}

// ---------------------------------------------------------------------------
// Module-level helpers
// ---------------------------------------------------------------------------

/// `_can_commit()` (account_document_import_mixin.py:20): `True` when the
/// current transaction may be committed.
///
/// The Python reads `modules.module.current_test`, which belongs to
/// `odoo/modules/module.py` (unit modules-loading) and is not ported yet. As
/// in `odoo::netsvc` (whose `LogRecord::test` carries the same flag), the
/// port reads `False` there — the server is not running tests — so a
/// `todo!()` would not help: it would panic on every import.
pub fn _can_commit() -> bool {
    // TODO(port): account_document_import_mixin.py:25 reads
    // modules.module.current_test (unit modules-loading); until that unit
    // exists the flag is False, like odoo::netsvc's LogRecord::test.
    !false
}

/// `rollbackable_transaction(cr)` (account_document_import_mixin.py:29): a
/// savepoint-less commit/rollback context manager.
///
/// Commits the cursor, then executes the code inside the context manager,
/// then tries to commit again. Rolls the cursor back if an exception was
/// raised. The Python `with` block becomes the ``body`` closure; raising
/// inside it is a returned `Err`.
///
/// ⚠️ Because this function commits the cursor, try to:
/// (1) do as much work as possible before calling it, and
/// (2) avoid triggering a SerializationError later in the request.
pub(crate) async fn rollbackable_transaction<F, Fut, T>(cr: &Cursor, body: F) -> OdooResult<T>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = OdooResult<T>>,
{
    if !_can_commit() {
        return body().await;
    }

    // We start by committing so that if we do a rollback in the error branch,
    // we don't lose all the progress that was done before this function was
    // called. If a SerializationError occurs here, no problem - nothing will
    // be committed and the whole request will be restarted by the `retrying`
    // mechanism.
    cr.commit().await?;
    match body().await {
        Ok(value) => {
            // Commit in order to trigger any SerializationError right now,
            // while we can still rollback.
            cr.commit().await?;
            Ok(value)
        }
        Err(err) => {
            cr.rollback().await?;
            Err(err)
        }
    }
}

/// `tree.findall(f'.//{tag}')`: the descendants (not the node itself) whose
/// tag matches exactly, in document order.
fn find_all<'d>(root: &XmlNode<'d>, tag: &str) -> Vec<XmlNode<'d>> {
    root.descendants().into_iter().filter(|node| node.tag().as_deref() == Some(tag)).collect()
}

/// `split_etree_on_tag(tree, tag)` (account_document_import_mixin.py:66):
/// split a tree that has multiple instances of a given tag into multiple
/// trees that each have a single instance of the tag.
///
/// That is, `<A><B>Some header</B><C>First</C><C>Second</C></A>` split on
/// `C` gives `<A><B>Some header</B><C>First</C></A>` and
/// `<A><B>Some header</B><C>Second</C></A>` (the kept `C` node is re-appended
/// at the end of its parent, like the Python does when it moves the node).
pub fn split_etree_on_tag(tree: &XmlTree, tag: &str) -> OdooResult<Vec<XmlTree>> {
    // tree = deepcopy(tree): the input tree is left untouched.
    let root = tree
        .root_element()
        .ok_or_else(|| OdooError::internal("split_etree_on_tag() on a tree without root element"))?;
    let nodes_to_split = find_all(&root, tag);

    // parent_node = nodes_to_split[0].getparent() — an IndexError in Python
    // when there is no matching node.
    if nodes_to_split.is_empty() {
        return Err(OdooError::internal("list index out of range"));
    }

    // Create a new tree for each node: a fresh copy in which every matching
    // node but the kept one is removed and the kept one is re-appended at the
    // end of `parent_node` (the Python moves the node to it, wherever it was
    // before).
    let mut trees = Vec::with_capacity(nodes_to_split.len());
    for keep_index in 0..nodes_to_split.len() {
        let dest = XmlTree::new();
        {
            // deepcopy(tree) into the new tree and attach it as its document
            // element, so that `tostring()` sees it.
            let copied_root = root.deepcopy_into(dest.as_document());
            let XmlNode::Element(copied_root_element) = copied_root else {
                return Err(OdooError::internal("deepcopy of the root element failed"));
            };
            dest.as_document().root().append_child(copied_root_element);
            let copied_root_node = dest
                .root_element()
                .ok_or_else(|| OdooError::internal("deepcopy of the tree lost its root element"))?;
            let copies = find_all(&copied_root_node, tag);
            // Remove all the nodes with the tag but the kept one.
            let parent_copy = copies[0].getparent();
            for (index, node) in copies.iter().enumerate() {
                if index != keep_index {
                    if let Some(node_parent) = node.getparent() {
                        node_parent.remove(node);
                    }
                }
            }
            // parent_node.append(node)
            let kept = copies[keep_index];
            if let Some(parent_copy) = parent_copy {
                parent_copy.append(kept);
            }
        }
        trees.push(dest);
    }
    Ok(trees)
}

/// `extract_pdf_embedded_files(filename, content)`
/// (account_document_import_mixin.py:110): the `(filename, content)` pairs of
/// the files embedded in the PDF, `[]` when it cannot be read.
pub fn extract_pdf_embedded_files(filename: &str, content: &[u8]) -> Vec<(String, Vec<u8>)> {
    let reader = match PdfReader::new(content) {
        Ok(reader) => reader,
        Err(e) => {
            // Malformed pdf
            logger().info(format!("Error when reading the pdf file \"{filename}\": {e}"));
            return Vec::new();
        }
    };

    // Python also catches (NotImplementedError, StructError, PdfReadError)
    // around get_attachments() and logs a warning; the port's
    // get_attachments() cannot fail — the decrypt('') of
    // `OdooPdfFileReader.get_attachments` runs while loading the document
    // (see `PdfReader::new`) — and returns [] when the file tree is missing.
    reader.get_attachments()
}

// ---------------------------------------------------------------------------
// The file_data dicts of the import framework
// ---------------------------------------------------------------------------

/// `file_data['decoder_info']['decoder']`: a decoder function takes the
/// record to extend, its file_data and whether the record is newly created,
/// and returns `None` when decoding succeeded or the reason it failed.
pub type DecoderFn = for<'a> fn(&'a Records, &'a mut FileData, bool) -> DecoderFuture<'a>;

pub type DecoderFuture<'a> = Pin<Box<dyn Future<Output = OdooResult<Option<String>>> + Send + 'a>>;

/// `file_data['decoder_info']`: a dict with a `decoder` function and a
/// `priority`; extensions may add other keys (kept in `extra`).
#[derive(Clone, Debug)]
pub struct DecoderInfo {
    /// The decoder function. `None` on a `decoder_info` that travelled
    /// through a dynamic call: the function cannot be serialized, and the
    /// callee recomputes it through `_get_edi_decoder` when needed.
    pub decoder: Option<DecoderFn>,
    pub priority: i64,
    /// The other keys of the Python dict, as written there.
    pub extra: Object,
}

/// The state of the `decoder_info` key of a file_data dict: absent (never
/// computed), `None` (computed, no decoder found) or the decoder dict.
#[derive(Clone, Debug)]
pub enum DecoderInfoState {
    /// `'decoder_info' not in file_data`
    Missing,
    /// `file_data['decoder_info'] is None`
    NoDecoder,
    /// `file_data['decoder_info']` is a dict with a `decoder`.
    Decoder(DecoderInfo),
}

impl DecoderInfoState {
    /// `(file_data['decoder_info'] or {}).get('priority', 0)`.
    pub fn priority_or_zero(&self) -> i64 {
        match self {
            DecoderInfoState::Decoder(info) => info.priority,
            _ => 0,
        }
    }
}

/// The `file_data` dicts used across the import framework: one attachment or
/// embedded file, in the shape the Python methods pass around.
///
/// The Python dicts are open; the keys the mixin knows are typed fields and
/// every other key lands in [`FileData::extra`] (e.g. the
/// `invoice_origin_from_description` key read by `account.move`).
#[derive(Clone)]
pub struct FileData {
    pub name: String,
    pub raw: Vec<u8>,
    pub mimetype: String,
    /// `origin_attachment`: the attachment the file comes from.
    pub origin_attachment: Option<Records>,
    /// `attachment`: the `ir.attachment` for this file, `None` for embedded
    /// files that were never turned into one.
    pub attachment: Option<Records>,
    /// `xml_tree`: `file_data['raw']` parsed as an XML tree. Python holds the
    /// lxml element; the port holds its serialized form — an sxd tree is not
    /// `Send`, so it cannot be carried across the `await` points of the
    /// calling convention, and consumers re-parse it on demand.
    pub xml_tree: Option<String>,
    pub import_file_type: Option<String>,
    pub origin_import_file_type: Option<String>,
    pub decoder_info: DecoderInfoState,
    /// The keys the mixin does not know about, as written there.
    pub extra: Object,
}

impl FileData {
    #[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
    /// A fresh file_data dict with only the mandatory keys (`name`, `raw`,
    /// `mimetype`), like `_unwrap_attachment` builds its embedded files.
    pub fn new(name: impl Into<String>, raw: Vec<u8>, mimetype: impl Into<String>) -> FileData {
        FileData {
            name: name.into(),
            raw,
            mimetype: mimetype.into(),
            origin_attachment: None,
            attachment: None,
            xml_tree: None,
            import_file_type: None,
            origin_import_file_type: None,
            decoder_info: DecoderInfoState::Missing,
            extra: Object::new(),
        }
    }
}

/// The keys of a file_data dict this mixin knows; every other key goes to
/// [`FileData::extra`].
const FILE_DATA_KEYS: [&str; 9] = [
    "name",
    "raw",
    "mimetype",
    "origin_attachment",
    "attachment",
    "xml_tree",
    "import_file_type",
    "origin_import_file_type",
    "decoder_info",
];

/// A recordset as the `Value` a dynamic call carries (contract §14): its
/// ids, `False` when empty or absent, like a falsy Python recordset.
fn ids_value(recs: Option<&Records>) -> OdooResult<Value> {
    let Some(recs) = recs else { return Ok(Value::Bool(false)) };
    if recs.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(recs.int_ids()?))
}

/// The recordset an attachment field of a wire file_data stands for.
fn browse_attachment(recs: &Records, value: Option<&Value>) -> OdooResult<Option<Records>> {
    match value {
        Some(value) if value.is_truthy() => {
            let ids = value
                .to_ids()
                .ok_or_else(|| OdooError::internal("an attachment of a file_data is not a list of ids"))?;
            Ok(Some(recs.model("ir.attachment").browse(ids)))
        }
        _ => Ok(None),
    }
}

/// Encode a file_data dict for a dynamic call (see the module header).
pub fn file_data_to_value(file_data: &FileData) -> OdooResult<Value> {
    let mut object = Object::new();
    object.insert("name".into(), Value::from(&file_data.name));
    object.insert("raw".into(), Value::binary(file_data.raw.clone()));
    object.insert("mimetype".into(), Value::from(&file_data.mimetype));
    object.insert("origin_attachment".into(), ids_value(file_data.origin_attachment.as_ref())?);
    object.insert("attachment".into(), ids_value(file_data.attachment.as_ref())?);
    object.insert(
        "xml_tree".into(),
        match &file_data.xml_tree {
            Some(xml_tree) => Value::from(xml_tree),
            None => Value::Null,
        },
    );
    object.insert(
        "import_file_type".into(),
        match &file_data.import_file_type {
            Some(import_file_type) => Value::from(import_file_type),
            None => Value::Null,
        },
    );
    object.insert(
        "origin_import_file_type".into(),
        match &file_data.origin_import_file_type {
            Some(origin_import_file_type) => Value::from(origin_import_file_type),
            None => Value::Null,
        },
    );
    match &file_data.decoder_info {
        DecoderInfoState::Missing => {}
        DecoderInfoState::NoDecoder => {
            object.insert("decoder_info".into(), Value::Null);
        }
        DecoderInfoState::Decoder(info) => {
            // The decoder function cannot travel through a dynamic call;
            // keep the plain data (the callee recomputes the decoder).
            let mut decoder_info = info.extra.clone();
            decoder_info.insert("priority".into(), Value::Int(info.priority));
            object.insert("decoder_info".into(), Value::Object(decoder_info));
        }
    }
    for (key, value) in &file_data.extra {
        object.insert(key.clone(), value.clone());
    }
    Ok(Value::Object(object))
}

/// Decode a wire file_data dict back into a [`FileData`].
pub fn file_data_from_value(recs: &Records, value: &Value) -> OdooResult<FileData> {
    let Some(object) = value.as_object() else {
        return Err(OdooError::internal("a file_data must be a dict"));
    };
    let name = object.opt_str("name")?.unwrap_or_default().to_string();
    let raw: Vec<u8> = object.opt("raw")?.unwrap_or_default();
    let mimetype = object.opt_str("mimetype")?.unwrap_or_default().to_string();
    let origin_attachment = browse_attachment(recs, object.get("origin_attachment"))?;
    let attachment = browse_attachment(recs, object.get("attachment"))?;
    let xml_tree = object.opt_str("xml_tree")?.map(str::to_string);
    let import_file_type = object.opt_str("import_file_type")?.map(str::to_string);
    let origin_import_file_type = object.opt_str("origin_import_file_type")?.map(str::to_string);
    let decoder_info = match object.get("decoder_info") {
        None => DecoderInfoState::Missing,
        Some(Value::Null) => DecoderInfoState::NoDecoder,
        Some(info) => DecoderInfoState::Decoder(decoder_info_from_value(info)?),
    };
    let extra = object
        .iter()
        .filter(|(key, _)| !FILE_DATA_KEYS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok(FileData {
        name,
        raw,
        mimetype,
        origin_attachment,
        attachment,
        xml_tree,
        import_file_type,
        origin_import_file_type,
        decoder_info,
        extra,
    })
}

fn decoder_info_from_value(value: &Value) -> OdooResult<DecoderInfo> {
    let Some(object) = value.as_object() else {
        return Err(OdooError::internal("a decoder_info must be a dict"));
    };
    Ok(DecoderInfo {
        // The decoder function cannot travel through a dynamic call.
        decoder: None,
        priority: object.opt("priority")?.unwrap_or(0),
        extra: object
            .iter()
            .filter(|(key, _)| key.as_str() != "decoder" && key.as_str() != "priority")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    })
}

/// The wire form of a list of file_data dicts.
pub fn files_data_to_value(files_data: &[FileData]) -> OdooResult<Value> {
    Ok(Value::from_vec(
        files_data.iter().map(file_data_to_value).collect::<OdooResult<Vec<_>>>()?,
    ))
}

/// The wire form of a list of file_data dicts, decoded.
pub fn files_data_from_value(recs: &Records, value: &Value) -> OdooResult<Vec<FileData>> {
    let Some(items) = value.as_slice() else {
        return Err(OdooError::internal("files_data must be a list of dicts"));
    };
    items.iter().map(|item| file_data_from_value(recs, item)).collect()
}

/// The wire form of groups of file_data dicts.
fn groups_to_value(groups: &[Vec<FileData>]) -> OdooResult<Value> {
    Ok(Value::from_vec(
        groups.iter().map(|group| files_data_to_value(group)).collect::<OdooResult<Vec<_>>>()?,
    ))
}

/// The wire form of groups of file_data dicts, decoded.
fn groups_from_value(recs: &Records, value: &Value) -> OdooResult<Vec<Vec<FileData>>> {
    let Some(items) = value.as_slice() else {
        return Err(OdooError::internal("file_data_groups must be a list of lists"));
    };
    items.iter().map(|group| files_data_from_value(recs, group)).collect()
}

// ---------------------------------------------------------------------------
// Dispatch helpers: the Python calls these methods on `self`, so the calls go
// through `recs.call` for the overrides of the other units to run.
// ---------------------------------------------------------------------------

/// `self._to_files_data(attachments)`.
async fn to_files_data_of(recs: &Records, attachments: &Records) -> OdooResult<Vec<FileData>> {
    let attachments = ids_value(Some(attachments))?;
    match recs.call("_to_files_data", &[attachments], &Object::new()).await? {
        Ret::Value(value) => files_data_from_value(recs, &value),
        _ => Err(OdooError::internal("_to_files_data() did not return a list of dicts")),
    }
}

/// `self._from_files_data(files_data)`.
async fn from_files_data_of(recs: &Records, files_data: &[FileData]) -> OdooResult<Records> {
    match recs.call("_from_files_data", &[files_data_to_value(files_data)?], &Object::new()).await? {
        Ret::Records(attachments) => Ok(attachments),
        _ => Err(OdooError::internal("_from_files_data() did not return a recordset")),
    }
}

/// `self._get_xml_tree(file_data)`.
async fn get_xml_tree_of(recs: &Records, file_data: &FileData) -> OdooResult<Option<String>> {
    match recs.call("_get_xml_tree", &[file_data_to_value(file_data)?], &Object::new()).await? {
        Ret::Value(Value::Str(xml)) => Ok(Some(xml)),
        _ => Ok(None),
    }
}

/// `self._get_import_file_type(file_data)`.
async fn get_import_file_type_of(recs: &Records, file_data: &FileData) -> OdooResult<Option<String>> {
    match recs.call("_get_import_file_type", &[file_data_to_value(file_data)?], &Object::new()).await? {
        Ret::Value(value) => Ok(value.as_str().map(str::to_string)),
        _ => Ok(None),
    }
}

/// `self._get_edi_decoder(file_data, new=new)`.
async fn get_edi_decoder_of(recs: &Records, file_data: &FileData, new: bool) -> OdooResult<DecoderInfoState> {
    let kwargs = vals! {
        "file_data": file_data_to_value(file_data)?,
        "new": new,
    };
    match recs.call("_get_edi_decoder", &[], &kwargs).await? {
        Ret::None => Ok(DecoderInfoState::NoDecoder),
        Ret::Value(Value::Null) => Ok(DecoderInfoState::NoDecoder),
        Ret::Value(info) => Ok(DecoderInfoState::Decoder(decoder_info_from_value(&info)?)),
        _ => Err(OdooError::internal("_get_edi_decoder() did not return a dict")),
    }
}

/// `self._unwrap_attachments(files_data, recurse=recurse)`.
async fn unwrap_attachments_of(recs: &Records, files_data: &[FileData], recurse: bool) -> OdooResult<Vec<FileData>> {
    let kwargs = vals! {"recurse": recurse};
    match recs.call("_unwrap_attachments", &[files_data_to_value(files_data)?], &kwargs).await? {
        Ret::Value(value) => files_data_from_value(recs, &value),
        _ => Err(OdooError::internal("_unwrap_attachments() did not return a list of dicts")),
    }
}

/// `self._unwrap_attachment(file_data, recurse=recurse)`.
async fn unwrap_attachment_of(recs: &Records, file_data: &FileData, recurse: bool) -> OdooResult<Vec<FileData>> {
    let kwargs = vals! {
        "file_data": file_data_to_value(file_data)?,
        "recurse": recurse,
    };
    match recs.call("_unwrap_attachment", &[], &kwargs).await? {
        Ret::Value(value) => files_data_from_value(recs, &value),
        _ => Err(OdooError::internal("_unwrap_attachment() did not return a list of dicts")),
    }
}

/// `self._get_similarity_score(filename1, filename2)`.
async fn get_similarity_score_of(recs: &Records, filename1: &str, filename2: &str) -> OdooResult<i64> {
    match recs
        .call(
            "_get_similarity_score",
            &[Value::from(filename1), Value::from(filename2)],
            &Object::new(),
        )
        .await?
    {
        Ret::Value(value) => value
            .to_i64()
            .ok_or_else(|| OdooError::internal("_get_similarity_score() did not return a number")),
        _ => Err(OdooError::internal("_get_similarity_score() did not return a number")),
    }
}

// ---------------------------------------------------------------------------
// AccountDocumentImportMixin
// ---------------------------------------------------------------------------

/// `account.document.import.mixin` (a `models.AbstractModel`): the machinery
/// to create business documents from attachments and to decode them.
pub struct AccountDocumentImportMixin;

impl ModelDef for AccountDocumentImportMixin {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.document.import.mixin")
            .description("Business document import mixin")
            .abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_create_records_from_attachments", _create_records_from_attachments).model(),
            Method::new(
                "_create_records_from_attachments_default_create_values",
                _create_records_from_attachments_default_create_values,
            )
            .model(),
            Method::new("_group_files_data_by_origin_attachment", _group_files_data_by_origin_attachment),
            Method::new(
                "_group_files_data_into_groups_of_mixed_types",
                _group_files_data_into_groups_of_mixed_types,
            ),
            Method::new(
                "_assign_attachment_to_group_of_different_type",
                _assign_attachment_to_group_of_different_type,
            ),
            Method::new(
                "_assign_attachment_to_group_with_same_origin_attachment",
                _assign_attachment_to_group_with_same_origin_attachment,
            ),
            Method::new("_get_similarity_score", _get_similarity_score),
            Method::new("_extend_with_attachments", _extend_with_attachments),
            Method::new("_get_edi_decoder", _get_edi_decoder),
            Method::new("_attachment_fields_to_clear", _attachment_fields_to_clear),
            Method::new(
                "_fix_attachments_on_record_from_files_data",
                _fix_attachments_on_record_from_files_data,
            ),
            Method::new("_should_attach_to_record", _should_attach_to_record),
            Method::new("_to_files_data", _to_files_data).model(),
            Method::new("_from_files_data", _from_files_data).model(),
            Method::new("_get_import_file_type", _get_import_file_type).model(),
            Method::new("_get_selected_import_file_data", _get_selected_import_file_data).model(),
            Method::new("_get_xml_tree", _get_xml_tree).model(),
            Method::new("_unwrap_attachments", _unwrap_attachments).model(),
            Method::new("_unwrap_attachment", _unwrap_attachment).model(),
            Method::new("_split_xml_into_new_attachments", _split_xml_into_new_attachments).model(),
        ]
    }
}

method! {
    /// `_create_records_from_attachments(self, attachments, grouping_method=None)`
    /// (account_document_import_mixin.py:131): for each attachment, create a
    /// corresponding record, and attempt to decode the attachment on the
    /// record.
    ///
    /// ⚠️ Because this method commits the cursor, try to:
    /// (1) do as much work as possible before calling this method, and
    /// (2) avoid triggering a SerializationError later in the request.
    async fn _create_records_from_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachments: Value = p
            .opt("attachments")?
            .ok_or_else(|| OdooError::internal("_create_records_from_attachments() missing 1 required positional argument: 'attachments'"))?;
        let grouping_method: Option<Value> = p.opt("grouping_method")?;
        p.done()?;

        // Python: `if grouping_method is None: grouping_method = self.
        // _group_files_data_by_origin_attachment` — a bound method cannot
        // travel through a dynamic call, so the port takes the method name.
        let grouping_method: String = match grouping_method {
            None | Some(Value::Null) => "_group_files_data_by_origin_attachment".to_string(),
            Some(Value::Str(name)) => name,
            Some(other) => {
                return Err(OdooError::internal(format!(
                    "'{}' object is not callable",
                    other.type_name()
                )));
            }
        };

        let attachments = browse_attachments_arg(recs, &attachments)?;
        let mut files_data = to_files_data_of(recs, &attachments).await?;

        // Extract embedded attachments
        files_data.extend(unwrap_attachments_of(recs, &files_data, true).await?);

        // Perform a grouping to determine how many invoices to create
        let groups_wire = match recs
            .call(&grouping_method, &[files_data_to_value(&files_data)?], &Object::new())
            .await?
        {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal(format!("{grouping_method}() did not return a list of groups"))),
        };
        let file_data_groups = groups_from_value(recs, &groups_wire)?;

        let default_create_values = match recs
            .call("_create_records_from_attachments_default_create_values", &[], &Object::new())
            .await?
        {
            Ret::Value(value) => Object::from_value(&value)?,
            _ => Object::new(),
        };
        // Python: `self.create([default_values] * len(file_data_groups))` — a
        // dispatched call, so the create() override of the model runs.
        let records = match recs
            .call(
                "create",
                &[Value::from_vec(vec![Value::Object(default_create_values.clone()); file_data_groups.len()])],
                &Object::new(),
            )
            .await?
        {
            Ret::Records(records) => records,
            _ => return Err(OdooError::internal("create() did not return a recordset")),
        };
        for (record, file_data_group) in records.iter().zip(file_data_groups.iter()) {
            let attachment_records = from_files_data_of(recs, file_data_group).await?;
            let record_id = record.id()?.as_i64().ok_or_else(|| {
                OdooError::internal("cannot attach files to a record that is not saved yet")
            })?;
            // Python: `attachment_records.write({'res_model': record._name, 'res_id': record.id})`
            attachment_records
                .call(
                    "write",
                    &[Value::Object(vals! {
                        "res_model": record.model_name(),
                        "res_id": record_id,
                    })],
                    &Object::new(),
                )
                .await?;
            // Python: `record.message_post(body=self.env._("This document was created from
            // the following attachment(s)."), attachment_ids=attachment_records.ids)`
            record
                .call(
                    "message_post",
                    &[],
                    &vals! {
                        "body": "This document was created from the following attachment(s).",
                        "attachment_ids": Value::from_vec(attachment_records.int_ids()?),
                    },
                )
                .await?;
        }

        // Call _extend_with_attachments at the end, because it commits the transaction.
        for (record, file_data_group) in records.iter().zip(file_data_groups.iter()) {
            let kwargs = vals! {
                "files_data": files_data_to_value(file_data_group)?,
                "new": true,
            };
            let record_extended = match record.call("_extend_with_attachments", &[], &kwargs).await? {
                Ret::Value(value) => value.is_truthy(),
                _ => false,
            };
            if !record_extended {
                // Python: `record.message_post(body=self.env._("There was an error while
                // importing the bill, you can find attached the incoming XML"))`
                record
                    .call(
                        "message_post",
                        &[],
                        &vals! {
                            "body": "There was an error while importing the bill, you can find attached the incoming XML",
                        },
                    )
                    .await?;
            }
        }

        Ok(Ret::Records(records))
    }
}

/// The `attachments` argument of `_create_records_from_attachments`: a
/// recordset of `ir.attachment`, travelling as ids.
fn browse_attachments_arg(recs: &Records, value: &Value) -> OdooResult<Records> {
    match value {
        Value::Null | Value::Bool(false) => Ok(recs.model("ir.attachment").browse(())),
        value => {
            let ids = value
                .to_ids()
                .ok_or_else(|| OdooError::internal("attachments must be a recordset of ir.attachment"))?;
            Ok(recs.model("ir.attachment").browse(ids))
        }
    }
}

method! {
    /// `_create_records_from_attachments_default_create_values(self)`
    /// (account_document_import_mixin.py:179): to be overridden in the models
    /// inheriting the mixin.
    async fn _create_records_from_attachments_default_create_values(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!({})))
    }
}

// ---------------------------------------------------------------------------
// Methods for grouping attachments
// ---------------------------------------------------------------------------

/// `_group_files_data_by_origin_attachment(files_data)`
/// (account_document_import_mixin.py:187): a naive grouping method which
/// assigns a file_data with an `origin_attachment` to the same group as its
/// origin, and the others to a new group each.
pub fn group_files_data_by_origin_attachment(files_data: Vec<FileData>) -> Vec<Vec<FileData>> {
    // Python: odoo.tools.groupby(files_data, key=lambda fd: fd['origin_attachment'])
    groupby(files_data, |file_data| file_data.origin_attachment.clone())
        .into_iter()
        .map(|(_, file_data_group)| file_data_group)
        .collect()
}

method! {
    /// `_group_files_data_by_origin_attachment(self, files_data)`
    /// (account_document_import_mixin.py:187).
    async fn _group_files_data_by_origin_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let files_data: Value = p
            .opt("files_data")?
            .ok_or_else(|| OdooError::internal("_group_files_data_by_origin_attachment() missing 1 required positional argument: 'files_data'"))?;
        p.done()?;
        let groups = group_files_data_by_origin_attachment(files_data_from_value(recs, &files_data)?);
        Ok(Ret::Value(groups_to_value(&groups)?))
    }
}

/// `_group_files_data_into_groups_of_mixed_types(files_data)`
/// (account_document_import_mixin.py:199): a grouping method with a heuristic
/// that dispatches files of the same type to different groups, but files of
/// different types to the same group. Suitable for grouping attachments
/// received through a journal mail alias.
pub async fn group_files_data_into_groups_of_mixed_types(
    recs: &Records,
    files_data: Vec<FileData>,
) -> OdooResult<Vec<Vec<FileData>>> {
    let mut files_data_with_origin_attachment = Vec::new();
    let mut files_data_without_origin_attachment = Vec::new();
    for mut file_data in files_data {
        if matches!(file_data.decoder_info, DecoderInfoState::Missing) {
            file_data.decoder_info = get_edi_decoder_of(recs, &file_data, true).await?;
        }

        if file_data.origin_attachment == file_data.attachment {
            files_data_without_origin_attachment.push(file_data);
        } else {
            files_data_with_origin_attachment.push(file_data);
        }
    }

    let mut groups: Vec<Vec<FileData>> = Vec::new();
    // First dispatch the files_data that don't have an origin_attachment.
    // Python: sorted(..., key=priority, reverse=True) — a stable sort, so
    // files with the same priority keep their order.
    files_data_without_origin_attachment.sort_by(|a, b| {
        b.decoder_info.priority_or_zero().cmp(&a.decoder_info.priority_or_zero())
    });
    for file_data in files_data_without_origin_attachment {
        assign_attachment_to_group_of_different_type(recs, file_data, &mut groups).await?;
    }

    // Then dispatch the files_data that have an origin_attachment.
    for file_data in files_data_with_origin_attachment {
        assign_attachment_to_group_with_same_origin_attachment(recs, file_data, &mut groups).await?;
    }

    Ok(groups)
}

method! {
    /// `_group_files_data_into_groups_of_mixed_types(self, files_data)`
    /// (account_document_import_mixin.py:199).
    async fn _group_files_data_into_groups_of_mixed_types(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let files_data: Value = p
            .opt("files_data")?
            .ok_or_else(|| OdooError::internal("_group_files_data_into_groups_of_mixed_types() missing 1 required positional argument: 'files_data'"))?;
        p.done()?;
        let groups = group_files_data_into_groups_of_mixed_types(recs, files_data_from_value(recs, &files_data)?).await?;
        Ok(Ret::Value(groups_to_value(&groups)?))
    }
}

/// `_assign_attachment_to_group_of_different_type(incoming_file_data, groups)`
/// (account_document_import_mixin.py:234): add the attachment to the group
/// which doesn't yet have an attachment of the same root type (attachments
/// with no root type don't clash with each other). If several groups are
/// available, the group with the highest filename similarity wins.
///
/// The Python mutates `groups` in place; the port takes it by `&mut` and the
/// registered method returns the updated groups (an in-place mutation cannot
/// travel through a dynamic call).
pub async fn assign_attachment_to_group_of_different_type(
    recs: &Records,
    incoming_file_data: FileData,
    groups: &mut Vec<Vec<FileData>>,
) -> OdooResult<()> {
    let incoming_type = incoming_file_data.import_file_type.as_deref();

    // If there are groups with different types, we choose the group which has
    // the highest filename similarity.
    let groups_with_different_type: Vec<usize> = groups
        .iter()
        .enumerate()
        .filter(|(_, group)| match incoming_type {
            None => true,
            Some(incoming_type) => {
                !group.iter().any(|file_data| file_data.import_file_type.as_deref() == Some(incoming_type))
            }
        })
        .map(|(index, _)| index)
        .collect();
    if !groups_with_different_type.is_empty() {
        // Python: sorted_by_similarity = sorted(..., key=max(similarity), reverse=True)
        // — a stable sort, so the first group with the maximal score wins.
        let mut best_position = 0;
        let mut best_score = group_similarity_score(recs, &incoming_file_data, &groups[groups_with_different_type[0]]).await?;
        for position in 1..groups_with_different_type.len() {
            let score =
                group_similarity_score(recs, &incoming_file_data, &groups[groups_with_different_type[position]]).await?;
            if score > best_score {
                best_score = score;
                best_position = position;
            }
        }
        groups[groups_with_different_type[best_position]].push(incoming_file_data);
        return Ok(());
    }

    // Otherwise, create a new group.
    groups.push(vec![incoming_file_data]);
    Ok(())
}

/// The `max(self._get_similarity_score(incoming_file_data['name'],
/// file_data['name']) for file_data in group)` of the sorting key. Python
/// raises a ValueError on an empty group; the port raises the same error.
async fn group_similarity_score(recs: &Records, incoming_file_data: &FileData, group: &[FileData]) -> OdooResult<i64> {
    let mut best: Option<i64> = None;
    for file_data in group {
        let score = get_similarity_score_of(recs, &incoming_file_data.name, &file_data.name).await?;
        if best.map_or(true, |best| score > best) {
            best = Some(score);
        }
    }
    best.ok_or_else(|| OdooError::internal("max() arg is an empty sequence"))
}

method! {
    /// `_assign_attachment_to_group_of_different_type(self, incoming_file_data,
    /// groups=[])` (account_document_import_mixin.py:234). The Python mutates
    /// `groups` in place and returns `None`; the port returns the updated
    /// groups, as an in-place mutation cannot travel through a dynamic call.
    async fn _assign_attachment_to_group_of_different_type(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let incoming_file_data: Value = p
            .opt("incoming_file_data")?
            .ok_or_else(|| OdooError::internal("_assign_attachment_to_group_of_different_type() missing 1 required positional argument: 'incoming_file_data'"))?;
        let groups: Value = p.get("groups", v!([]))?;
        p.done()?;
        let incoming_file_data = file_data_from_value(recs, &incoming_file_data)?;
        let mut groups = groups_from_value(recs, &groups)?;
        assign_attachment_to_group_of_different_type(recs, incoming_file_data, &mut groups).await?;
        Ok(Ret::Value(groups_to_value(&groups)?))
    }
}

/// `_assign_attachment_to_group_with_same_origin_attachment(incoming_file_data,
/// groups)` (account_document_import_mixin.py:261): attachments that come
/// from the same origin attachment are added to the same group. The Python
/// mutates `groups` in place; the port takes it by `&mut` (see
/// [`assign_attachment_to_group_of_different_type`]).
pub async fn assign_attachment_to_group_with_same_origin_attachment(
    recs: &Records,
    incoming_file_data: FileData,
    groups: &mut Vec<Vec<FileData>>,
) -> OdooResult<()> {
    let _ = recs;
    for group in groups.iter_mut() {
        if group
            .iter()
            .any(|file_data| file_data.origin_attachment == incoming_file_data.origin_attachment)
        {
            group.push(incoming_file_data);
            return Ok(());
        }
    }
    groups.push(vec![incoming_file_data]);
    Ok(())
}

method! {
    /// `_assign_attachment_to_group_with_same_origin_attachment(self,
    /// incoming_file_data, groups=[])` (account_document_import_mixin.py:261).
    /// Returns the updated groups, like
    /// `_assign_attachment_to_group_of_different_type`.
    async fn _assign_attachment_to_group_with_same_origin_attachment(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let incoming_file_data: Value = p
            .opt("incoming_file_data")?
            .ok_or_else(|| OdooError::internal("_assign_attachment_to_group_with_same_origin_attachment() missing 1 required positional argument: 'incoming_file_data'"))?;
        let groups: Value = p.get("groups", v!([]))?;
        p.done()?;
        let incoming_file_data = file_data_from_value(recs, &incoming_file_data)?;
        let mut groups = groups_from_value(recs, &groups)?;
        assign_attachment_to_group_with_same_origin_attachment(recs, incoming_file_data, &mut groups).await?;
        Ok(Ret::Value(groups_to_value(&groups)?))
    }
}

/// `_get_similarity_score(filename1, filename2)`
/// (account_document_import_mixin.py:272): the similarity of two filenames,
/// defined as the length of the largest common substring —
/// `difflib.SequenceMatcher(a=filename1, b=filename2,
/// autojunk=False).find_longest_match().size`. Only the size is used, so the
/// position tie-breaking of difflib (first in `filename1`, then first in
/// `filename2`) is not needed.
pub fn get_similarity_score(filename1: &str, filename2: &str) -> i64 {
    // difflib works on sequences of elements; Python strings are sequences of
    // unicode code points.
    let filename1: Vec<char> = filename1.chars().collect();
    let filename2: Vec<char> = filename2.chars().collect();
    // Longest common substring, the dynamic programming of difflib's
    // find_longest_match, keeping only the best size.
    let mut previous = vec![0usize; filename2.len() + 1];
    let mut best = 0usize;
    for i in 1..=filename1.len() {
        let mut current = vec![0usize; filename2.len() + 1];
        for j in 1..=filename2.len() {
            if filename1[i - 1] == filename2[j - 1] {
                current[j] = previous[j - 1] + 1;
                best = best.max(current[j]);
            }
        }
        previous = current;
    }
    best as i64
}

method! {
    /// `_get_similarity_score(self, filename1, filename2)`
    /// (account_document_import_mixin.py:272).
    async fn _get_similarity_score(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let filename1: String = p
            .opt("filename1")?
            .ok_or_else(|| OdooError::internal("_get_similarity_score() missing 1 required positional argument: 'filename1'"))?;
        let filename2: String = p
            .opt("filename2")?
            .ok_or_else(|| OdooError::internal("_get_similarity_score() missing 1 required positional argument: 'filename2'"))?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(get_similarity_score(&filename1, &filename2))))
    }
}

// ---------------------------------------------------------------------------
// Decoder framework
// ---------------------------------------------------------------------------

/// The message the chatter gets for one attachment, built from its file_data
/// (the `_get_attachment_name` closure of `_extend_with_attachments`).
async fn get_attachment_name(_recs: &Records, file_data: &FileData) -> OdooResult<String> {
    let filename = &file_data.name;
    let root_filename = match &file_data.origin_attachment {
        Some(origin_attachment) => origin_attachment.get("name").await?.to_string(),
        None => return Err(OdooError::internal("KeyError: 'origin_attachment'")),
    };
    // Python formats the type with %s: None reads as "None".
    let import_file_type =
        file_data.import_file_type.clone().unwrap_or_else(|| "None".to_string());
    if file_data.attachment.as_ref().map_or(true, |attachment| attachment.is_empty()) {
        // self.env._("'%(filename)s' (extracted from '%(root_filename)s', type=%(type)s)", **params)
        Ok(format!("'{filename}' (extracted from '{root_filename}', type={import_file_type})"))
    } else {
        // self.env._("'%(filename)s' (type=%(type)s)", **params)
        Ok(format!("'{filename}' (type={import_file_type})"))
    }
}

/// `extend_with_attachments(files_data, new)` — the implementation of
/// `_extend_with_attachments` over [`FileData`] values.
///
/// Extends/enhances a business document with one or more attachments: only
/// the attachment with the highest priority is used, through the appropriate
/// decoder. Returns whether at least one document was successfully imported.
///
/// ⚠️ Because this method commits the cursor, try to:
/// (1) do as much work as possible before calling this method, and
/// (2) avoid triggering a SerializationError later in the request.
pub async fn extend_with_attachments(recs: &Records, files_data: &mut [FileData], new: bool) -> OdooResult<bool> {
    recs.ensure_one()?;

    let selected = get_selected_import_file_data(recs, files_data, new).await?;
    let has_decoder = matches!(&files_data[selected].decoder_info, DecoderInfoState::Decoder(_));
    let priority = files_data[selected].decoder_info.priority_or_zero();
    if !has_decoder || priority == 0 {
        let names = Value::from_vec(files_data.iter().map(|file_data| Value::from(&file_data.name)));
        logger().info(format!(
            "Attachment(s) {names} not imported: no suitable decoder found.",
        ));
        return Ok(false);
    }

    // What the body of `with rollbackable_transaction(...)` reports: whether
    // a reason not to import was posted on the record.
    #[derive(Debug, PartialEq, Eq)]
    enum DecodeOutcome {
        Imported,
        NotImported,
    }

    let name = files_data[selected].name.clone();
    let cr = recs.env().cr().clone();
    let outcome: OdooResult<DecodeOutcome> = rollbackable_transaction(&cr, || {
        let files_data = &mut *files_data;
        async move {
            // This may trigger both database errors (e.g. SQL constraints)
            // and application errors (e.g. UserError / ValidationError).
            // In both cases, we want to roll back and log an error on the
            // record.
            let reason: Option<String> = match &files_data[selected].decoder_info {
                DecoderInfoState::Decoder(info) => match info.decoder {
                    Some(decoder) => decoder(recs, &mut files_data[selected], new).await?,
                    None => {
                        return Err(OdooError::internal(
                            "decoder_info carries no decoder function (see FileData wire encoding)",
                        ));
                    }
                },
                _ => {
                    return Err(OdooError::internal(
                        "decoder_info carries no decoder function (see FileData wire encoding)",
                    ));
                }
            };
            if let Some(reason) = reason {
                // Python: self.message_post(body=self.env._(
                //     "Attachment %(filename)s not imported: %(reason)s",
                //     filename=..., reason=reason))
                let filename = files_data[selected].name.clone();
                recs.call(
                    "message_post",
                    &[],
                    &vals! {
                        "body": format!("Attachment {filename} not imported: {reason}"),
                    },
                )
                .await?;
                return Ok(DecodeOutcome::NotImported);
            }
            Ok(DecodeOutcome::Imported)
        }
    })
    .await;

    match outcome {
        // Python: `except RedirectWarning: raise`
        Err(err) if matches!(err, OdooError::RedirectWarning { .. }) => return Err(err),
        Err(err) => {
            // Python: _logger.exception("Error importing attachment %s on record %s", ...)
            logger().error(format!("Error importing attachment {name} on record {recs}: {err}"));

            // Python: self.sudo().message_post(body=Markup("%s<br/><br/>%s<br/>%s") % (...))
            // — Markup interpolates with the arguments HTML-escaped.
            let filename = get_attachment_name(recs, &files_data[selected]).await?;
            let body = format!(
                "{}<br/><br/>{}<br/>{}",
                html_escape(&Value::from(format!("Error importing attachment {filename}:"))),
                html_escape(&Value::from("This specific error occurred during the import:")),
                html_escape(&Value::from(format!("{err}"))),
            );
            recs.sudo(true)
                .call("message_post", &[], &vals! {"body": body})
                .await?;
            return Ok(false);
        }
        Ok(DecodeOutcome::NotImported) => return Ok(false),
        Ok(DecodeOutcome::Imported) => {}
    }
    Ok(true)
}

method! {
    /// `_extend_with_attachments(self, files_data, new=False)`
    /// (account_document_import_mixin.py:287): extend/enhance a business
    /// document with one or more attachments. Returns `True` when a document
    /// was successfully imported.
    async fn _extend_with_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let files_data: Value = p
            .opt("files_data")?
            .ok_or_else(|| OdooError::internal("_extend_with_attachments() missing 1 required positional argument: 'files_data'"))?;
        let new: bool = p.opt("new")?.unwrap_or(false);
        p.done()?;
        let mut files_data = files_data_from_value(recs, &files_data)?;
        let imported = extend_with_attachments(recs, &mut files_data, new).await?;
        if imported {
            Ok(Ret::Value(v!(true)))
        } else {
            Ok(Ret::None)
        }
    }
}

method! {
    /// `_get_edi_decoder(self, file_data, new=False)`
    /// (account_document_import_mixin.py:361): main method that should be
    /// overridden to implement decoders for various file types. The base
    /// implementation returns `None` (no decoder).
    async fn _get_edi_decoder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let file_data: Value = p
            .opt("file_data")?
            .ok_or_else(|| OdooError::internal("_get_edi_decoder() missing 1 required positional argument: 'file_data'"))?;
        let _new: bool = p.opt("new")?.unwrap_or(false);
        p.done()?;
        // Python: `pass` — the file_data is only read by the overrides.
        let _ = (recs, file_data);
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Helpers to consistently attach/unattach attachments to records
// ---------------------------------------------------------------------------

method! {
    /// `_attachment_fields_to_clear(self)` (account_document_import_mixin.py:377):
    /// the fields that should be cleared when an attachment is unattached
    /// from the record.
    async fn _attachment_fields_to_clear(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_fix_attachments_on_record_from_files_data(self, valid_files_data,
    /// extra_files_data)` (account_document_import_mixin.py:381): attach the
    /// attachments of the valid files to the record and detach the extra
    /// ones.
    async fn _fix_attachments_on_record_from_files_data(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let valid_files_data: Value = p
            .opt("valid_files_data")?
            .ok_or_else(|| OdooError::internal("_fix_attachments_on_record_from_files_data() missing 1 required positional argument: 'valid_files_data'"))?;
        let extra_files_data: Value = p
            .opt("extra_files_data")?
            .ok_or_else(|| OdooError::internal("_fix_attachments_on_record_from_files_data() missing 1 required positional argument: 'extra_files_data'"))?;
        p.done()?;
        recs.ensure_one()?;

        let model_name = recs.model_name();
        let record_id = recs
            .id()?
            .as_i64()
            .ok_or_else(|| OdooError::internal("cannot fix the attachments of a record that is not saved yet"))?;

        // Python: filtered(lambda a: a.res_model != self._name or a.res_id != self.id)
        let valid_attachments = from_files_data_of(recs, &files_data_from_value(recs, &valid_files_data)?)
            .await?
            .filtered(|attachment| {
                let model_name = model_name.to_string();
                let record_id = record_id;
                Box::pin(async move {
                    let res_model = attachment.get("res_model").await?;
                    let res_id = attachment.get("res_id").await?;
                    Ok(
                        !res_model.py_eq(&Value::from(model_name))
                            || !res_id.py_eq(&Value::Int(record_id)),
                    )
                })
            })
            .await?;
        // Python: filtered(lambda a: a.res_model == self._name and not a.res_field)
        let extra_attachments = from_files_data_of(recs, &files_data_from_value(recs, &extra_files_data)?)
            .await?
            .filtered(|attachment| {
                let model_name = model_name.to_string();
                Box::pin(async move {
                    let res_model = attachment.get("res_model").await?;
                    let res_field = attachment.get("res_field").await?;
                    Ok(res_model.py_eq(&Value::from(model_name)) && !res_field.is_truthy())
                })
            })
            .await?;
        valid_attachments
            .call(
                "write",
                &[Value::Object(vals! {
                    "res_model": model_name,
                    "res_id": record_id,
                })],
                &Object::new(),
            )
            .await?;
        extra_attachments
            .call(
                "write",
                &[Value::Object(vals! {
                    "res_model": Value::Bool(false),
                    "res_id": 0,
                })],
                &Object::new(),
            )
            .await?;
        Ok(Ret::None)
    }
}

/// The mimetypes `_should_attach_to_record` displays on a record.
const ATTACHABLE_MIMETYPES: [&str; 10] = [
    "text/csv",
    "application/pdf",
    "application/vnd.ms-excel",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.oasis.opendocument.spreadsheet",
    "application/msword",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.ms-powerpoint",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "application/vnd.oasis.opendocument.presentation",
];

/// `should_attach_to_record(attachment)` — the implementation of
/// `_should_attach_to_record`: whether a given attachment should be displayed
/// in the record's attachments.
pub async fn should_attach_to_record(recs: &Records, attachment: &Records) -> OdooResult<bool> {
    // Python: `if not attachment or attachment.res_field`
    if attachment.is_empty() {
        return Ok(false);
    }
    if attachment.get("res_field").await?.is_truthy() {
        return Ok(false);
    }

    let mimetype = attachment.get("mimetype").await?.to_string();
    if mimetype.starts_with("image/") {
        // Python: `return not self.env.context.get('from_email')`
        return Ok(!matches!(
            recs.env().context().get("from_email"),
            Some(from_email) if from_email.is_truthy()
        ));
    }

    Ok(ATTACHABLE_MIMETYPES.contains(&mimetype.as_str()))
}

method! {
    /// `_should_attach_to_record(self, attachment)`
    /// (account_document_import_mixin.py:388).
    async fn _should_attach_to_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachment: Value = p
            .opt("attachment")?
            .ok_or_else(|| OdooError::internal("_should_attach_to_record() missing 1 required positional argument: 'attachment'"))?;
        p.done()?;
        let attachment = browse_attachments_arg(recs, &attachment)?;
        Ok(Ret::Value(v!(should_attach_to_record(recs, &attachment).await?)))
    }
}

// -------------------------------------------------------------------------
// Helpers to convert between ir.attachment and file_data dicts
// -------------------------------------------------------------------------

/// `to_files_data(attachments)` — the implementation of `_to_files_data`:
/// convert an ir.attachment recordset into the intermediate `files_data`
/// format used by the import framework.
pub async fn to_files_data(recs: &Records, attachments: &Records) -> OdooResult<Vec<FileData>> {
    let mut files_data = Vec::with_capacity(attachments.len());
    for attachment in attachments.iter() {
        // Python: attachment.name / attachment.raw.content / attachment.mimetype
        let name = attachment.get("name").await?.to_string();
        let raw = attachment.get("raw").await?;
        let raw = raw.as_binary().map(|bytes| bytes.to_vec()).unwrap_or_default();
        let mimetype = attachment.get("mimetype").await?.to_string();
        let mut file_data = FileData {
            name,
            raw,
            mimetype,
            origin_attachment: Some(attachment.clone()),
            attachment: Some(attachment.clone()),
            xml_tree: None,
            import_file_type: None,
            origin_import_file_type: None,
            decoder_info: DecoderInfoState::Missing,
            extra: Object::new(),
        };
        file_data.xml_tree = get_xml_tree_of(recs, &file_data).await?;
        file_data.import_file_type = get_import_file_type_of(recs, &file_data).await?;
        file_data.origin_import_file_type = file_data.import_file_type.clone();
        files_data.push(file_data);
    }
    Ok(files_data)
}

method! {
    /// `_to_files_data(self, attachments)` (account_document_import_mixin.py:414).
    async fn _to_files_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachments: Value = p
            .opt("attachments")?
            .ok_or_else(|| OdooError::internal("_to_files_data() missing 1 required positional argument: 'attachments'"))?;
        p.done()?;
        let attachments = browse_attachments_arg(recs, &attachments)?;
        let files_data = to_files_data(recs, &attachments).await?;
        Ok(Ret::Value(files_data_to_value(&files_data)?))
    }
}

method! {
    /// `_from_files_data(self, files_data)` (account_document_import_mixin.py:436):
    /// convert a `files_data` list-of-dicts back into an ir.attachment
    /// recordset (embedded files that were never turned into ir.attachments
    /// are omitted).
    async fn _from_files_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let files_data: Value = p
            .opt("files_data")?
            .ok_or_else(|| OdooError::internal("_from_files_data() missing 1 required positional argument: 'files_data'"))?;
        p.done()?;
        let files_data = files_data_from_value(recs, &files_data)?;
        // Python: self.env['ir.attachment'].union(fd['attachment'] for fd in files_data if fd.get('attachment'))
        let attachments: Vec<Records> = files_data.into_iter().filter_map(|file_data| file_data.attachment).collect();
        Ok(Ret::Records(recs.model("ir.attachment").union(attachments)?))
    }
}

/// `get_import_file_type(file_data)` — the implementation of
/// `_get_import_file_type`: identify a file's format. Returns `'pdf'` for
/// PDF files, `None` for everything else (the overrides of the other units
/// know the other formats).
pub fn get_import_file_type(file_data: &FileData) -> Option<String> {
    if file_data.mimetype.contains("pdf") || file_data.name.ends_with(".pdf") {
        return Some("pdf".to_string());
    }
    None
}

method! {
    /// `_get_import_file_type(self, file_data)` (account_document_import_mixin.py:448).
    async fn _get_import_file_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let file_data: Value = p
            .opt("file_data")?
            .ok_or_else(|| OdooError::internal("_get_import_file_type() missing 1 required positional argument: 'file_data'"))?;
        p.done()?;
        let file_data = file_data_from_value(recs, &file_data)?;
        Ok(Ret::from(get_import_file_type(&file_data).map(Value::from)))
    }
}

/// The `(decoder_info is not None, priority)` sorting key of
/// `_get_selected_import_file_data`.
fn selection_key(file_data: &FileData) -> (u8, i64) {
    match &file_data.decoder_info {
        DecoderInfoState::Decoder(_) => (1, file_data.decoder_info.priority_or_zero()),
        _ => (0, 0),
    }
}

/// `get_selected_import_file_data(files_data, new)` — the implementation of
/// `_get_selected_import_file_data`: fill the missing `decoder_info` keys and
/// return the position of the selected file data (Python sorts the list and
/// returns its first dict; the port selects the maximum and leaves the list
/// untouched).
///
/// Python sorts `files_data` with `reverse=True`, a stable sort: the files
/// with the same key keep their order, so the first maximum wins.
pub async fn get_selected_import_file_data(
    recs: &Records,
    files_data: &mut [FileData],
    new: bool,
) -> OdooResult<usize> {
    for file_data in files_data.iter_mut() {
        if matches!(file_data.decoder_info, DecoderInfoState::Missing) {
            file_data.decoder_info = get_edi_decoder_of(recs, file_data, new).await?;
        }
    }

    let mut selected: Option<usize> = None;
    for (index, file_data) in files_data.iter().enumerate() {
        let better = match selected {
            None => true,
            Some(selected) => selection_key(file_data) > selection_key(&files_data[selected]),
        };
        if better {
            selected = Some(index);
        }
    }
    // Python: sorted(...)[0] — an IndexError on an empty list.
    selected.ok_or_else(|| OdooError::internal("list index out of range"))
}

method! {
    /// `_get_selected_import_file_data(self, files_data, new=False)`
    /// (account_document_import_mixin.py:454): return the file data selected
    /// for import according to decoder priority.
    async fn _get_selected_import_file_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let files_data: Value = p
            .opt("files_data")?
            .ok_or_else(|| OdooError::internal("_get_selected_import_file_data() missing 1 required positional argument: 'files_data'"))?;
        let new: bool = p.opt("new")?.unwrap_or(false);
        p.done()?;
        let mut files_data = files_data_from_value(recs, &files_data)?;
        let selected = get_selected_import_file_data(recs, &mut files_data, new).await?;
        Ok(Ret::Value(file_data_to_value(&files_data[selected])?))
    }
}

/// lxml's `XMLParser(remove_comments=True)`: drop the comment nodes, merging
/// their tail into the previous sibling's tail (or the parent's text), the
/// way lxml does at parse time.
fn remove_comments(root: &XmlNode) {
    for node in root.iter(None) {
        if !node.is_comment() {
            continue;
        }
        let Some(parent) = node.getparent() else { continue };
        let tail = node.tail().unwrap_or_default();
        match node.getprevious() {
            Some(previous) => {
                let mut merged = previous.tail().unwrap_or_default();
                merged.push_str(&tail);
                previous.set_tail(Some(&merged));
            }
            None => {
                let mut merged = parent.text().unwrap_or_default();
                merged.push_str(&tail);
                parent.set_text(Some(&merged));
            }
        }
        parent.remove(&node);
    }
}

/// `get_xml_tree(file_data)` — the implementation of `_get_xml_tree`: parse
/// `file_data['raw']` into an XML tree and return its serialized form, `None`
/// when it is not one (the port stores the tree as a string; see
/// [`FileData::xml_tree`]).
///
/// The `resolve_entities=False` of the Python parser has no equivalent: the
/// sxd parser only knows the five predefined entities (as in
/// `odoo_tools::xml_utils::get_xml_file_tree`).
pub fn get_xml_tree(file_data: &FileData) -> OdooResult<Option<String>> {
    // Python: `data = file_data['raw']; if not isinstance(data, BinaryValue):
    // data = BinaryBytes(data)` — the port stores `raw` as bytes, always a
    // BinaryBytes.
    let data = BinaryBytes::new(file_data.raw.clone(), "");
    if (file_data.mimetype.contains("text/plain")
        && (data.mimetype().ends_with("/xml") || file_data.name.ends_with(".xml")))
        || file_data.mimetype.ends_with("/xml")
    {
        // XML attachments received by mail have a 'text/plain' mimetype.
        return match XmlTree::parse_bytes(data.content()) {
            Ok(tree) => {
                if let Some(root) = tree.root_element() {
                    remove_comments(&root);
                }
                Ok(Some(tree.tostring()?))
            }
            Err(e) => {
                // Python catches etree.ParseError
                logger().info(format!(
                    "Error when reading the xml file \"{}\": {e}",
                    file_data.name,
                ));
                Ok(None)
            }
        };
    }
    Ok(None)
}

method! {
    /// `_get_xml_tree(self, file_data)` (account_document_import_mixin.py:478):
    /// parse file_data['raw'] into an XML tree. Can be overridden if custom
    /// decoding is needed.
    async fn _get_xml_tree(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let file_data: Value = p
            .opt("file_data")?
            .ok_or_else(|| OdooError::internal("_get_xml_tree() missing 1 required positional argument: 'file_data'"))?;
        p.done()?;
        let file_data = file_data_from_value(recs, &file_data)?;
        Ok(Ret::Value(match get_xml_tree(&file_data)? {
            Some(xml_tree) => Value::from(xml_tree),
            None => Value::Null,
        }))
    }
}

method! {
    /// `_unwrap_attachments(self, files_data, recurse=True)`
    /// (account_document_import_mixin.py:496): unwrap and return any embedded
    /// files.
    async fn _unwrap_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let files_data: Value = p
            .opt("files_data")?
            .ok_or_else(|| OdooError::internal("_unwrap_attachments() missing 1 required positional argument: 'files_data'"))?;
        let recurse: bool = p.opt("recurse")?.unwrap_or(true);
        p.done()?;
        let files_data = files_data_from_value(recs, &files_data)?;
        let mut unwrapped = Vec::new();
        // Python: list(itertools.chain(*(...)))
        for file_data in &files_data {
            unwrapped.extend(unwrap_attachment_of(recs, file_data, recurse).await?);
        }
        Ok(Ret::Value(files_data_to_value(&unwrapped)?))
    }
}

/// `unwrap_attachment(file_data, recurse)` — the implementation of
/// `_unwrap_attachment`: unwrap a single attachment and return its embedded
/// attachments.
pub async fn unwrap_attachment(recs: &Records, file_data: &FileData, recurse: bool) -> OdooResult<Vec<FileData>> {
    let mut embedded: Vec<FileData> = Vec::new();
    if file_data.import_file_type.as_deref() == Some("pdf") && !file_data.raw.is_empty() {
        for (filename, content) in extract_pdf_embedded_files(&file_data.name, &file_data.raw) {
            // Python: 'raw': content or b'', 'mimetype': guess_mimetype(content)
            let mimetype = guess_mimetype(&content, "application/octet-stream");
            let mut embedded_file_data = FileData {
                name: filename,
                raw: if content.is_empty() { Vec::new() } else { content },
                mimetype,
                attachment: None,
                origin_attachment: file_data.origin_attachment.clone(),
                xml_tree: None,
                import_file_type: None,
                origin_import_file_type: file_data.origin_import_file_type.clone(),
                decoder_info: DecoderInfoState::Missing,
                extra: Object::new(),
            };
            embedded_file_data.xml_tree = get_xml_tree_of(recs, &embedded_file_data).await?;
            embedded_file_data.import_file_type = get_import_file_type_of(recs, &embedded_file_data).await?;
            embedded.push(embedded_file_data);
        }
    }

    if !embedded.is_empty() && recurse {
        // Python: embedded.extend(self._unwrap_attachments(embedded)) —
        // recurse defaults to True.
        embedded.extend(unwrap_attachments_of(recs, &embedded, true).await?);
    }

    Ok(embedded)
}

method! {
    /// `_unwrap_attachment(self, file_data, recurse=True)`
    /// (account_document_import_mixin.py:506): unwrap a single attachment and
    /// return its embedded attachments.
    async fn _unwrap_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let file_data: Value = p
            .opt("file_data")?
            .ok_or_else(|| OdooError::internal("_unwrap_attachment() missing 1 required positional argument: 'file_data'"))?;
        let recurse: bool = p.opt("recurse")?.unwrap_or(true);
        p.done()?;
        let file_data = file_data_from_value(recs, &file_data)?;
        let embedded = unwrap_attachment(recs, &file_data, recurse).await?;
        Ok(Ret::Value(files_data_to_value(&embedded)?))
    }
}

method! {
    /// `_split_xml_into_new_attachments(self, file_data, tag)`
    /// (account_document_import_mixin.py:537): split an XML file into
    /// multiple files on a given tag; each business document beyond the first
    /// gets its own attachment.
    async fn _split_xml_into_new_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let file_data: Value = p
            .opt("file_data")?
            .ok_or_else(|| OdooError::internal("_split_xml_into_new_attachments() missing 1 required positional argument: 'file_data'"))?;
        let tag: String = p
            .opt("tag")?
            .ok_or_else(|| OdooError::internal("_split_xml_into_new_attachments() missing 1 required positional argument: 'tag'"))?;
        p.done()?;
        let file_data = file_data_from_value(recs, &file_data)?;
        let new_files_data = split_xml_into_new_attachments(recs, &file_data, &tag).await?;
        Ok(Ret::Value(files_data_to_value(&new_files_data)?))
    }
}

/// `split_xml_into_new_attachments(file_data, tag)` — the implementation of
/// `_split_xml_into_new_attachments`.
pub async fn split_xml_into_new_attachments(
    recs: &Records,
    file_data: &FileData,
    tag: &str,
) -> OdooResult<Vec<FileData>> {
    // Python: file_data['xml_tree'].findall(...) — an AttributeError when the
    // tree is None.
    let Some(xml_source) = &file_data.xml_tree else {
        return Err(OdooError::internal("'NoneType' object has no attribute 'findall'"));
    };
    // The tree only lives in this scope: an sxd tree is not Send (see
    // [`FileData::xml_tree`]), so it cannot cross the awaits below.
    let attachment_vals: Vec<Object> = {
        let xml_tree = XmlTree::parse_str(xml_source)?;
        let root = xml_tree
            .root_element()
            .ok_or_else(|| OdooError::internal("the xml_tree of the file_data has no root element"))?;
        let mut attachment_vals = Vec::new();
        if find_all(&root, tag).len() > 1 {
            // Create a new xml tree for each invoice beyond the first
            let trees = split_etree_on_tag(&xml_tree, tag)?;
            // Python: filename_without_extension, _dummy, extension = name.rpartition('.')
            let (filename_without_extension, extension) = match file_data.name.rsplit_once('.') {
                Some((without_extension, extension)) => {
                    (without_extension.to_string(), extension.to_string())
                }
                None => (String::new(), file_data.name.clone()),
            };
            for (offset, tree) in trees.iter().enumerate().skip(1) {
                // Python: enumerate(trees[1:], start=2) — the tree at index 1
                // is file number 2.
                let filename_index = (offset + 1) as i64;
                attachment_vals.push(vals! {
                    "name": format!("{filename_without_extension}_{filename_index}.{extension}"),
                    "raw": Value::binary(tree.tostring()?.into_bytes()),
                });
            }
        }
        attachment_vals
    };
    let mut new_files_data = Vec::new();
    if !attachment_vals.is_empty() {
        // Python: self.env['ir.attachment'].create(attachment_vals) — a
        // dispatched call, so an ir.attachment create() override runs.
        let created_attachments =
            match recs
                .model("ir.attachment")
                .call("create", &[Value::from_vec(attachment_vals)], &Object::new())
                .await?
            {
                Ret::Records(attachments) => attachments,
                _ => return Err(OdooError::internal("ir.attachment.create() did not return a recordset")),
            };

        new_files_data.extend(to_files_data_of(recs, &created_attachments).await?);
    }
    Ok(new_files_data)
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::models::base_model_methods;
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the base method chains plus `extra` on a class, like the
    /// registry composition does (most-derived first).
    fn install_base_methods(mut class: ModelClass, extra: Vec<Method>) -> ModelClass {
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in extra {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, chain) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(chain)));
        }
        class
    }

    /// A registry with a minimal `ir.attachment` (and its `res_field`
    /// comodel) and the mixin's methods installed on it (at runtime they
    /// reach `ir.attachment` through the `_inherit` of the concrete models).
    fn test_registry() -> Arc<Registry> {
        let mut attachment_class = ModelClass::new("ir.attachment", ModelMeta::new("ir.attachment"));
        attachment_class.fields.insert("id".into(), defined("ir.attachment", FieldDef::id()));
        attachment_class
            .fields
            .insert("name".into(), defined("ir.attachment", FieldDef::char("name")));
        attachment_class
            .fields
            .insert("mimetype".into(), defined("ir.attachment", FieldDef::char("mimetype")));
        attachment_class
            .fields
            .insert("raw".into(), defined("ir.attachment", FieldDef::binary("raw")));
        attachment_class
            .fields
            .insert("res_model".into(), defined("ir.attachment", FieldDef::char("res_model")));
        attachment_class
            .fields
            .insert("res_id".into(), defined("ir.attachment", FieldDef::integer("res_id")));
        attachment_class.fields.insert(
            "res_field".into(),
            defined("ir.attachment", FieldDef::many2one("res_field", "ir.model.fields")),
        );
        let attachment_class = install_base_methods(attachment_class, AccountDocumentImportMixin.methods());

        let mut ir_model_fields = ModelClass::new("ir.model.fields", ModelMeta::new("ir.model.fields"));
        ir_model_fields.fields.insert("id".into(), defined("ir.model.fields", FieldDef::id()));
        let ir_model_fields = install_base_methods(ir_model_fields, Vec::new());

        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("ir.attachment", Arc::new(attachment_class));
        registry.set_model("ir.model.fields", Arc::new(ir_model_fields));
        Arc::new(registry)
    }

    fn test_env() -> Environment {
        Environment::detached(test_registry())
    }

    /// A `Db`-id `ir.attachment` recordset with the given values in the
    /// field cache (the tests never touch the database).
    async fn attachment(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("ir.attachment").browse([Id::Db(id)]);
        recs.update_cache(values, false).await.unwrap();
        recs
    }

    fn file_data(name: &str, raw: &[u8], mimetype: &str) -> FileData {
        FileData::new(name, raw.to_vec(), mimetype)
    }

    /// A file_data with its `import_file_type` already computed.
    fn typed_file_data(name: &str, raw: &[u8], mimetype: &str, import_file_type: &str) -> FileData {
        let mut file_data = file_data(name, raw, mimetype);
        file_data.import_file_type = Some(import_file_type.to_string());
        file_data.origin_import_file_type = Some(import_file_type.to_string());
        file_data
    }

    // -- module-level helpers ------------------------------------------------

    /// The doctest of `split_etree_on_tag`.
    #[test]
    fn test_split_etree_on_tag() {
        let tree = XmlTree::parse_str("<A><B>Some header</B><C>First</C><C>Second</C></A>").unwrap();
        let trees = split_etree_on_tag(&tree, "C").unwrap();
        assert_eq!(trees.len(), 2);
        assert_eq!(trees[0].tostring().unwrap(), "<A><B>Some header</B><C>First</C></A>");
        assert_eq!(trees[1].tostring().unwrap(), "<A><B>Some header</B><C>Second</C></A>");
        // the original tree is left untouched
        assert_eq!(
            tree.tostring().unwrap(),
            "<A><B>Some header</B><C>First</C><C>Second</C></A>",
        );
    }

    /// The kept node is re-appended at the END of its parent, like the Python
    /// does when it moves the node.
    #[test]
    fn test_split_etree_on_tag_appends_at_the_end() {
        let tree = XmlTree::parse_str("<A><C>1</C><B>x</B><C>2</C></A>").unwrap();
        let trees = split_etree_on_tag(&tree, "C").unwrap();
        assert_eq!(trees[0].tostring().unwrap(), "<A><B>x</B><C>1</C></A>");
        assert_eq!(trees[1].tostring().unwrap(), "<A><B>x</B><C>2</C></A>");
    }

    #[test]
    fn test_split_etree_on_tag_without_node_is_an_index_error() {
        let tree = XmlTree::parse_str("<A><B>x</B></A>").unwrap();
        let error = match split_etree_on_tag(&tree, "C") {
            Err(error) => error,
            Ok(_) => panic!("expected an error"),
        };
        assert_eq!(error.to_string(), "list index out of range");
    }

    #[test]
    fn test_extract_pdf_embedded_files_on_a_malformed_pdf() {
        // Python logs an info and returns []
        let attachments = extract_pdf_embedded_files("broken.pdf", b"definitely not a pdf");
        assert!(attachments.is_empty());
    }

    #[test]
    fn test_get_similarity_score_is_the_largest_common_substring() {
        assert_eq!(get_similarity_score("invoice_1.pdf", "invoice_2.pdf"), "invoice_".len() as i64);
        assert_eq!(get_similarity_score("", "abc"), 0);
        assert_eq!(get_similarity_score("abc", ""), 0);
        assert_eq!(get_similarity_score("abc", "abc"), 3);
        assert_eq!(get_similarity_score("aaa", "aa"), 2);
        // similarity is not a prefix/suffix measure
        assert_eq!(get_similarity_score("xabcy", "qabcq"), 3);
    }

    // -- file_data dicts -----------------------------------------------------

    #[tokio::test]
    async fn test_file_data_wire_round_trip() {
        let env = test_env();
        let recs = env.model("ir.attachment").browse([Id::Db(3)]);
        let mut file_data = file_data("bill.xml", b"<a/>", "application/xml");
        file_data.attachment = Some(recs.clone());
        file_data.origin_attachment = Some(recs.clone());
        file_data.import_file_type = Some("xml".to_string());
        file_data.origin_import_file_type = Some("pdf".to_string());
        file_data.decoder_info = DecoderInfoState::NoDecoder;
        file_data.extra.insert("invoice_origin_from_description".to_string(), v!(true));

        let wire = file_data_to_value(&file_data).unwrap();
        let decoded = file_data_from_value(&recs, &wire).unwrap();
        assert_eq!(decoded.name, "bill.xml");
        assert_eq!(decoded.raw, b"<a/>");
        assert_eq!(decoded.mimetype, "application/xml");
        assert_eq!(decoded.import_file_type.as_deref(), Some("xml"));
        assert_eq!(decoded.origin_import_file_type.as_deref(), Some("pdf"));
        assert!(matches!(decoded.decoder_info, DecoderInfoState::NoDecoder));
        // the recordsets travel as their ids
        assert_eq!(decoded.attachment.unwrap().ids(), recs.ids());
        assert_eq!(decoded.origin_attachment.unwrap().ids(), recs.ids());
        // unknown keys land in extra
        assert_eq!(
            decoded.extra.get("invoice_origin_from_description"),
            Some(&v!(true)),
        );
    }

    #[tokio::test]
    async fn test_file_data_wire_loses_the_decoder_function() {
        let env = test_env();
        let recs = env.model("ir.attachment").browse([Id::Db(1)]);
        let mut with_decoder = file_data("a.pdf", b"%PDF", "application/pdf");
        with_decoder.decoder_info = DecoderInfoState::Decoder(DecoderInfo {
            decoder: None,
            priority: 5,
            extra: Object::new(),
        });
        let decoded = file_data_from_value(&recs, &file_data_to_value(&with_decoder).unwrap()).unwrap();
        match decoded.decoder_info {
            DecoderInfoState::Decoder(info) => {
                assert_eq!(info.priority, 5);
                assert!(info.decoder.is_none(), "the decoder function cannot travel");
            }
            other => panic!("expected a decoder info, got {other:?}"),
        }
        // a never-computed decoder_info stays absent on the wire
        let plain = file_data("a.pdf", b"%PDF", "application/pdf");
        let wire = file_data_to_value(&plain).unwrap();
        assert!(!wire.as_object().unwrap().contains_key("decoder_info"));
        let decoded = file_data_from_value(&recs, &wire).unwrap();
        assert!(matches!(decoded.decoder_info, DecoderInfoState::Missing));
    }

    // -- grouping ------------------------------------------------------------

    #[tokio::test]
    async fn test_group_files_data_by_origin_attachment() {
        let env = test_env();
        let origin1 = Some(env.model("ir.attachment").browse([Id::Db(1)]));
        let origin2 = Some(env.model("ir.attachment").browse([Id::Db(2)]));
        let mut first = file_data("a.pdf", b"a", "application/pdf");
        first.origin_attachment = origin1.clone();
        let mut second = file_data("b.pdf", b"b", "application/pdf");
        second.origin_attachment = origin2.clone();
        let mut third = file_data("c.xml", b"c", "application/xml");
        third.origin_attachment = origin1;
        // odoo.tools.groupby: every file_data under the same origin attachment
        let groups = group_files_data_by_origin_attachment(vec![first, second, third]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[0][0].name, "a.pdf");
        assert_eq!(groups[0][1].name, "c.xml");
        assert_eq!(groups[1].len(), 1);
        assert_eq!(groups[1][0].name, "b.pdf");
    }

    #[tokio::test]
    async fn test_assign_attachment_to_group_of_different_type() {
        let env = test_env();
        let recs = env.model("ir.attachment").browse([Id::Db(1)]);
        let mut groups: Vec<Vec<FileData>> = Vec::new();
        assign_attachment_to_group_of_different_type(&recs, typed_file_data("a.pdf", b"a", "application/pdf", "pdf"), &mut groups)
            .await
            .unwrap();
        assign_attachment_to_group_of_different_type(&recs, typed_file_data("b.pdf", b"b", "application/pdf", "pdf"), &mut groups)
            .await
            .unwrap();
        // same type: a new group each
        assert_eq!(groups.len(), 2);
        // a file of another type joins the group with the most similar name
        assign_attachment_to_group_of_different_type(&recs, typed_file_data("a.xml", b"x", "application/xml", "xml"), &mut groups)
            .await
            .unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[0][1].name, "a.xml");
        // a file with no import_file_type joins any group
        assign_attachment_to_group_of_different_type(&recs, file_data("zzz", b"z", "application/octet-stream"), &mut groups)
            .await
            .unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 3);
    }

    #[tokio::test]
    async fn test_assign_attachment_to_group_with_same_origin_attachment() {
        let env = test_env();
        let recs = env.model("ir.attachment").browse([Id::Db(1)]);
        let origin = Some(recs.clone());
        let mut groups: Vec<Vec<FileData>> = Vec::new();
        let mut first = typed_file_data("a.pdf", b"a", "application/pdf", "pdf");
        first.origin_attachment = origin.clone();
        let mut second = typed_file_data("a_embedded.xml", b"x", "application/xml", "xml");
        second.origin_attachment = origin.clone();
        let third = typed_file_data("b.pdf", b"b", "application/pdf", "pdf");
        assign_attachment_to_group_with_same_origin_attachment(&recs, first, &mut groups).await.unwrap();
        assign_attachment_to_group_with_same_origin_attachment(&recs, second, &mut groups).await.unwrap();
        assign_attachment_to_group_with_same_origin_attachment(&recs, third, &mut groups).await.unwrap();
        // same origin: same group; different origin: a new group
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[1].len(), 1);
    }

    #[tokio::test]
    async fn test_group_files_data_into_groups_of_mixed_types() {
        let env = test_env();
        let recs = env.model("ir.attachment").browse([Id::Db(1)]);
        // one PDF, one JPG and one XML: all in a single group; two PDFs: two groups
        let groups = group_files_data_into_groups_of_mixed_types(
            &recs,
            vec![
                typed_file_data("bill1.pdf", b"1", "application/pdf", "pdf"),
                typed_file_data("bill2.pdf", b"2", "application/pdf", "pdf"),
                typed_file_data("scan.jpg", b"3", "image/jpeg", "jpg"),
                typed_file_data("bill1.xml", b"4", "application/xml", "xml"),
            ],
        )
        .await
        .unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 3);
        assert_eq!(groups[1].len(), 1);
        assert_eq!(groups[1][0].name, "bill2.pdf");
    }

    // -- import file type / xml tree ------------------------------------------

    #[test]
    fn test_get_import_file_type() {
        assert_eq!(get_import_file_type(&file_data("a", b"", "application/pdf")), Some("pdf".to_string()));
        assert_eq!(get_import_file_type(&file_data("a.pdf", b"", ""),), Some("pdf".to_string()));
        // Python endswith is case-sensitive
        assert_eq!(get_import_file_type(&file_data("A.PDF", b"", "")), None);
        assert_eq!(get_import_file_type(&file_data("a.xml", b"", "application/xml")), None);
    }

    #[test]
    fn test_get_xml_tree_parses_and_removes_comments() {
        // a text/plain mimetype with a .xml name: XML attachments received by mail
        let mut file_data = file_data(
            "bill.xml",
            b"<?xml version='1.0'?><Invoices><!-- a note --><Inv><Amt>1</Amt></Inv><!-- tail note --></Invoices>",
            "text/plain",
        );
        let xml = get_xml_tree(&file_data).unwrap().unwrap();
        assert!(!xml.contains("<!--"), "comments are removed: {xml}");
        assert!(xml.starts_with("<Invoices>"), "{xml}");
        assert_eq!(xml, "<Invoices><Inv><Amt>1</Amt></Inv></Invoices>", "tails merge");

        // a text/plain mimetype, no .xml name and non-XML content: no tree
        // (the content-sniffed mimetype of the raw data is not */xml either)
        file_data.name = "bill.txt".to_string();
        file_data.raw = b"plain text".to_vec();
        assert!(get_xml_tree(&file_data).unwrap().is_none());

        // an /xml mimetype is enough
        file_data.name = "bill.dat".to_string();
        file_data.raw = b"<a/>".to_vec();
        file_data.mimetype = "application/xml".to_string();
        assert!(get_xml_tree(&file_data).unwrap().is_some());

        // invalid XML: None (Python catches etree.ParseError)
        file_data.raw = b"<not closed".to_vec();
        assert!(get_xml_tree(&file_data).unwrap().is_none());
    }

    // -- selection -------------------------------------------------------------

    #[tokio::test]
    async fn test_get_selected_import_file_data() {
        let env = test_env();
        let recs = env.model("ir.attachment").browse([Id::Db(1)]);
        let mut files_data = vec![file_data("a.xml", b"a", "application/xml"), file_data("b.pdf", b"b", "application/pdf")];
        // no decoder anywhere: the first file is selected (stable sort)
        let selected = get_selected_import_file_data(&recs, &mut files_data, false).await.unwrap();
        assert_eq!(selected, 0);
        assert!(matches!(files_data[0].decoder_info, DecoderInfoState::NoDecoder));
        assert!(matches!(files_data[1].decoder_info, DecoderInfoState::NoDecoder));

        // a decoder with a priority wins
        let mut files_data = vec![
            file_data("a.xml", b"a", "application/xml"),
            file_data("b.pdf", b"b", "application/pdf"),
        ];
        files_data[1].decoder_info = DecoderInfoState::Decoder(DecoderInfo {
            decoder: None,
            priority: 5,
            extra: Object::new(),
        });
        let selected = get_selected_import_file_data(&recs, &mut files_data, false).await.unwrap();
        assert_eq!(selected, 1);
    }

    #[tokio::test]
    async fn test_get_selected_import_file_data_on_an_empty_list() {
        let env = test_env();
        let recs = env.model("ir.attachment").browse([Id::Db(1)]);
        let mut files_data = Vec::new();
        // Python: sorted(...)[0] raises IndexError
        let error = get_selected_import_file_data(&recs, &mut files_data, false).await.unwrap_err();
        assert_eq!(error.to_string(), "list index out of range");
    }

    // -- registered methods ----------------------------------------------------

    #[tokio::test]
    async fn test_registered_similarity_score() {
        let env = test_env();
        let recs = env.model("ir.attachment").browse([Id::Db(1)]);
        let Ret::Value(score) = recs
            .call(
                "_get_similarity_score",
                &[v!("invoice_1.pdf"), v!("invoice_2.pdf")],
                &Object::new(),
            )
            .await
            .unwrap()
        else {
            panic!("expected a number");
        };
        assert_eq!(score.to_i64(), Some("invoice_".len() as i64));
    }

    #[tokio::test]
    async fn test_registered_attachment_fields_to_clear() {
        let env = test_env();
        let recs = env.model("ir.attachment").browse([Id::Db(1)]);
        let Ret::Value(fields) = recs.call("_attachment_fields_to_clear", &[], &Object::new()).await.unwrap()
        else {
            panic!("expected a list");
        };
        assert_eq!(fields, v!([]));
    }

    #[tokio::test]
    async fn test_registered_should_attach_to_record() {
        let env = test_env();
        // an image is attached unless the record comes from an email
        let image = attachment(&env, 1, vals! {"res_field": Value::Bool(false), "mimetype": "image/png"}).await;
        let Ret::Value(attached) = image.call("_should_attach_to_record", &[ids_value(Some(&image)).unwrap()], &Object::new()).await.unwrap() else {
            panic!("expected a bool");
        };
        assert!(attached.is_truthy());
        let Ret::Value(attached) = image
            .with_context(vals! {"from_email": true})
            .call("_should_attach_to_record", &[ids_value(Some(&image)).unwrap()], &Object::new())
            .await
            .unwrap()
        else {
            panic!("expected a bool");
        };
        assert!(!attached.is_truthy());

        // a res_field attachment is never displayed
        let field_attachment = attachment(&env, 2, vals! {"res_field": Value::Int(1), "mimetype": "application/pdf"}).await;
        let Ret::Value(attached) = field_attachment
            .call("_should_attach_to_record", &[ids_value(Some(&field_attachment)).unwrap()], &Object::new())
            .await
            .unwrap()
        else {
            panic!("expected a bool");
        };
        assert!(!attached.is_truthy());

        // plain documents are attached, unknown mimetypes are not
        let pdf = attachment(&env, 3, vals! {"res_field": Value::Bool(false), "mimetype": "application/pdf"}).await;
        let Ret::Value(attached) = pdf.call("_should_attach_to_record", &[ids_value(Some(&pdf)).unwrap()], &Object::new()).await.unwrap() else {
            panic!("expected a bool");
        };
        assert!(attached.is_truthy());
        let exe = attachment(&env, 4, vals! {"res_field": Value::Bool(false), "mimetype": "application/octet-stream"}).await;
        let Ret::Value(attached) = exe.call("_should_attach_to_record", &[ids_value(Some(&exe)).unwrap()], &Object::new()).await.unwrap() else {
            panic!("expected a bool");
        };
        assert!(!attached.is_truthy());
    }

    // -- transaction helpers -----------------------------------------------------

    #[tokio::test]
    async fn test_rollbackable_transaction_commits_and_rolls_back() {
        let env = Environment::null_cursor(test_registry());
        let cr = env.cr().clone();
        assert!(_can_commit(), "the current_test flag is not set");

        let value = rollbackable_transaction(&cr, || async { Ok::<i64, OdooError>(42) })
            .await
            .unwrap();
        assert_eq!(value, 42);

        // a failure rolls the cursor back and propagates
        let error = rollbackable_transaction(&cr, || async { Err::<i64, OdooError>(OdooError::user("boom")) })
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "boom");
    }
}
