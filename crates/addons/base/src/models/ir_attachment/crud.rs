//! Port of the CRUD part of `odoo/addons/base/models/ir_attachment.py`
//! (unit base-ir-attachment): `_compute_res_name`, `write`, `copy_data`,
//! `unlink`, `create`, the access tokens, `action_get`,
//! `_get_serve_attachment`, `regenerate_assets_bundles`, `_upload_file`,
//! `_to_http_stream`, `_is_remote_source`, `_can_return_content` and
//! `_migrate_remote_to_local` (ir_attachment.py:945-1247).

use std::io::Write;
use std::path::{Path, PathBuf};

use odoo::prelude::*;
use odoo_orm::fields_binary::binary_content;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_http::stream::{Stream, StreamEtag, StreamType};
// the streaming digest calls of `_upload_file` (`Sha1` is the crate's)
use sha1::Digest;

use super::{
    call_records, call_value, config_parameter_str, context_has_create_from_stream, file_fname,
    sha1_hex, uuid4, uuid4_hex16, CREATE_FROM_STREAM_FLAG, DEFAULT_BUFFER_SIZE, Sha1,
};
use super::access::{add_model_id, inaccessible_comodel_records, ModelIds};
use super::contents::{check_contents_impl, get_datas_related_values_impl, index_content};
use super::storage::{file_write_impl, full_path, storage, FileSource};

/// The uploaded file the Python `_upload_file(self, file: io.IOBase, ...)`
/// reads (the port's stand-in for the `httprequest.files` stream, which no
/// model unit can reach -- see the status file).
///
/// `Send`: the stream is held across awaits of the `_upload_file` future.
pub trait UploadStream: Send {
    /// `file.read(size)`: one chunk (short reads allowed, like file objects).
    fn read_chunk(&mut self, size: usize) -> std::io::Result<Vec<u8>>;
    /// `file.seek(0)`.
    fn seek_start(&mut self) -> std::io::Result<()>;
    /// `getattr(file, 'name', None)`: the path of a file-backed stream (the
    /// hard-link fast path), `None` for in-memory streams.
    fn path(&self) -> Option<&Path>;
}

/// `file.read(size)`: retry short reads until the size is reached or the
/// stream ends (the shape of a regular file's `read`).
fn read_up_to(file: &mut impl std::io::Read, size: usize) -> std::io::Result<Vec<u8>> {
    let mut buffer = vec![0u8; size];
    let mut filled = 0;
    while filled < size {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    buffer.truncate(filled);
    Ok(buffer)
}

/// `file.read()` without a size: the whole stream.
fn read_all(file: &mut dyn UploadStream) -> std::io::Result<Vec<u8>> {
    let mut content = Vec::new();
    loop {
        let chunk = file.read_chunk(DEFAULT_BUFFER_SIZE)?;
        if chunk.is_empty() {
            break;
        }
        content.extend_from_slice(&chunk);
    }
    Ok(content)
}

impl UploadStream for std::fs::File {
    fn read_chunk(&mut self, size: usize) -> std::io::Result<Vec<u8>> {
        read_up_to(self, size)
    }
    fn seek_start(&mut self) -> std::io::Result<()> {
        std::io::Seek::seek(self, std::io::SeekFrom::Start(0)).map(|_| ())
    }
    fn path(&self) -> Option<&Path> {
        None
    }
}

impl UploadStream for std::io::Cursor<Vec<u8>> {
    fn read_chunk(&mut self, size: usize) -> std::io::Result<Vec<u8>> {
        read_up_to(self, size)
    }
    fn seek_start(&mut self) -> std::io::Result<()> {
        std::io::Seek::seek(self, std::io::SeekFrom::Start(0)).map(|_| ())
    }
    fn path(&self) -> Option<&Path> {
        None
    }
}

/// A file-backed stream: `file.name` is known, so `_upload_file` can check it
/// on disk and hard-link it into the filestore.
pub struct NamedUploadFile {
    pub file: std::fs::File,
    pub name: PathBuf,
}

impl UploadStream for NamedUploadFile {
    fn read_chunk(&mut self, size: usize) -> std::io::Result<Vec<u8>> {
        read_up_to(&mut self.file, size)
    }
    fn seek_start(&mut self) -> std::io::Result<()> {
        std::io::Seek::seek(&mut self.file, std::io::SeekFrom::Start(0)).map(|_| ())
    }
    fn path(&self) -> Option<&Path> {
        Some(&self.name)
    }
}

/// The `.part` suffix of the temporary upload files
/// (`NamedTemporaryFile(..., suffix='.part')`).
const FILE_SUFFIX_PART: &str = ".part";

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5), in the Python file order.
// ---------------------------------------------------------------------------

super::method! {
    /// `_compute_res_name(self)`: the display name of the referenced record.
    pub async fn _compute_res_name(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        for attachment in recs.iter() {
            let res_model = attachment.get("res_model").await?;
            let res_id = attachment.get("res_id").await?;
            if res_model.is_truthy() && res_id.is_truthy() {
                let record = recs
                    .model(res_model.as_str().unwrap_or_default())
                    .browse(res_id.as_i64().unwrap_or_default());
                let display_name = record.get("display_name").await?;
                attachment.set("res_name", display_name).await?;
            } else {
                attachment.set("res_name", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

super::method! {
    /// `_default_company_id(self)`: the `default=lambda self: self.env.company`
    /// of the `company_id` field.
    pub async fn _default_company_id(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Records(recs.env().company().await?))
    }
}

super::method! {
    /// `write(self, vals)`.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p
            .get::<Value>("vals", Value::Null)?
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("write() expects a dict of values"))?;
        p.done()?;
        recs.check_access("write").await?;
        if vals.get("res_model").is_some_and(Value::is_truthy)
            || vals.get("res_id").is_some_and(Value::is_truthy)
        {
            let mut model_and_ids: ModelIds = Vec::new();
            if vals.contains_key("res_model") && vals.contains_key("res_id") {
                add_model_id(
                    &mut model_and_ids,
                    vals.get("res_model").cloned().unwrap_or(Value::Null),
                    vals.get("res_id").cloned().unwrap_or(Value::Null),
                );
            } else {
                for record in recs.iter() {
                    let model = vals
                        .get("res_model")
                        .filter(|value| value.is_truthy())
                        .cloned()
                        .unwrap_or(record.get("res_model").await?);
                    let id = vals
                        .get("res_id")
                        .filter(|value| value.is_truthy())
                        .cloned()
                        .unwrap_or(record.get("res_id").await?);
                    add_model_id(&mut model_and_ids, model, id);
                }
            }
            if !inaccessible_comodel_records(recs, &model_and_ids, "write").await?.is_empty() {
                return Err(OdooError::access(
                    "Sorry, you are not allowed to access this document.",
                ));
            }
        }
        // remove computed field depending of raw
        for field in ["file_size", "checksum", "store_fname"] {
            vals.shift_remove(field);
        }
        if vals.contains_key("mimetype") || vals.contains_key("raw") {
            vals = check_contents_impl(recs, vals).await?;
        }
        let had_name = vals.contains_key("name");
        let had_raw = vals.contains_key("raw");
        let had_url = vals.contains_key("url");
        let had_type = vals.contains_key("type");
        cx.call_super(recs, &[Value::Object(vals)], kwargs).await?;
        if had_name && !had_raw {
            recs.invalidate_recordset(Some(&["raw"]), true).await?;
        }
        if had_url || had_type {
            recs.call("_check_serving_attachments", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

super::method! {
    /// `copy_data(self, default=None)`: keep the content so that the
    /// checksum / store_fname are recomputed for the copy.
    pub async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let default = default.unwrap_or_default();
        let keeps_content = !(default.contains_key("db_datas") || default.contains_key("raw"));
        let ret = cx.call_super(recs, args, kwargs).await?;
        let vals_list = match ret {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("copy_data did not return a value")),
        };
        let mut rows: Vec<Value> = Vec::new();
        if let Some(items) = vals_list.as_slice() {
            for (attachment, vals) in recs.iter().zip(items) {
                match vals {
                    Value::Object(vals) => {
                        let mut vals = vals.clone();
                        if keeps_content {
                            // ensure the content is kept and recomputes
                            // checksum/store_fname
                            vals.insert("raw".to_string(), attachment.get("raw").await?);
                        }
                        rows.push(Value::Object(vals));
                    }
                    other => rows.push(other.clone()),
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(rows)))
    }
}

super::method! {
    /// `unlink(self)`: first delete in the database, *then* in the filesystem
    /// if the database allowed it. Helps avoid errors when concurrent
    /// transactions are deleting the same file, and some of the transactions
    /// are rolled back by PostgreSQL (due to concurrent updates detection).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // OrderedSet(attach.store_fname for attach in self if attach.store_fname)
        let mut to_delete: Vec<String> = Vec::new();
        for attach in recs.iter() {
            let store_fname = attach.get("store_fname").await?;
            if let Some(fname) = store_fname.as_str().filter(|name| !name.is_empty()) {
                let fname = fname.to_string();
                if !to_delete.contains(&fname) {
                    to_delete.push(fname);
                }
            }
        }
        cx.call_super(recs, args, kwargs).await?;
        for file_path in to_delete {
            recs.call("_file_delete", &[v!(file_path)], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

super::method! {
    /// `create(self, vals_list)`: check the contents, derive the related
    /// columns, create the records, and write the files after the database
    /// accepted the rows.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals_list", Value::Null)?;
        let _rest = p.remaining();
        let mut vals_list: Vec<Object> = vals_value
            .as_slice()
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        item.as_object().cloned().ok_or_else(|| {
                            OdooError::internal("create() expects a list of dicts of values")
                        })
                    })
                    .collect::<OdooResult<Vec<_>>>()
            })
            .transpose()?
            .ok_or_else(|| OdooError::internal("create() expects a list of dicts of values"))?;

        let mut record_tuple_set: Vec<(Value, Value)> = Vec::new();

        if !context_has_create_from_stream(recs) {
            // remove computed field depending of raw
            for vals in &mut vals_list {
                vals.insert("file_size".to_string(), Value::Int(0));
                vals.insert("checksum".to_string(), Value::Bool(false));
                vals.insert("store_fname".to_string(), Value::Bool(false));
            }
        }
        let mut raw_map: Vec<(String, Value)> = Vec::new();

        for slot in &mut vals_list {
            let mut values = std::mem::take(slot);
            values = check_contents_impl(recs, values).await?;
            // `if raw := values.pop('raw', None)`
            let raw = values.shift_remove("raw").filter(|value| value.is_truthy());
            if let Some(raw) = raw {
                let mimetype = values.get("mimetype").cloned().unwrap_or(Value::Null);
                let related = get_datas_related_values_impl(recs, &raw, &mimetype).await?;
                let fname = related
                    .get("store_fname")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string);
                for (key, value) in related {
                    values.insert(key, value);
                }
                if let Some(fname) = fname {
                    if !raw_map.iter().any(|(name, _)| name == &fname) {
                        raw_map.push((fname, raw));
                    }
                }
            }

            // 'check()' only uses res_model and res_id from values, and make an exists.
            // We can group the values by model, res_id to make only one query when
            // creating multiple attachments on a single record.
            let record_tuple = (
                values.get("res_model").cloned().unwrap_or(Value::Null),
                values.get("res_id").cloned().unwrap_or(Value::Null),
            );
            if !record_tuple_set
                .iter()
                .any(|(model, id)| model.py_eq(&record_tuple.0) && id.py_eq(&record_tuple.1))
            {
                record_tuple_set.push(record_tuple);
            }
            *slot = values;
        }

        // don't use possible contextual recordset for check, see commit for details
        let mut model_and_ids: ModelIds = Vec::new();
        for (res_model, res_id) in &record_tuple_set {
            add_model_id(&mut model_and_ids, res_model.clone(), res_id.clone());
        }
        if !inaccessible_comodel_records(recs, &model_and_ids, "write")
            .await?
            .is_empty()
        {
            return Err(OdooError::access(
                "Sorry, you are not allowed to access this document.",
            ));
        }
        let rows = vals_list.into_iter().map(Value::Object).collect::<Vec<_>>();
        let records = call_records(
            cx.call_super(recs, &[Value::from_vec(rows)], kwargs).await?,
            "create",
        )?;
        for (fname, raw) in raw_map {
            // with raw.open() as f: self._file_write(fname, f)
            recs.call("_file_write", &[v!(fname), raw], &Object::new()).await?;
        }
        records.call("_check_serving_attachments", &[], &Object::new()).await?;
        Ok(Ret::Records(records))
    }
}

super::method! {
    /// `_post_add_create(self, **kwargs)`: no-op for `ir.attachment` (the
    /// TODO of the Python source renamed it `_post_upload` in master).
    pub async fn _post_add_create(recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // TODO master: rename to _post_upload, better indicating its usage
        let _ = (recs, kwargs);
        Ok(Ret::None)
    }
}

super::method! {
    /// `generate_access_token(self)`: the `access_token` of each attachment,
    /// generating the missing ones.
    pub async fn generate_access_token(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut tokens: Vec<Value> = Vec::new();
        for attachment in recs.iter() {
            let existing = attachment.get("access_token").await?;
            if existing.is_truthy() {
                tokens.push(existing);
                continue;
            }
            let access_token = call_value(
                recs.call("_generate_access_token", &[], &Object::new()).await?,
                "_generate_access_token",
            )?;
            let mut vals = Object::new();
            vals.insert("access_token".to_string(), access_token.clone());
            attachment.call("write", &[Value::Object(vals)], &Object::new()).await?;
            tokens.push(access_token);
        }
        Ok(Ret::Value(Value::from_vec(tokens)))
    }
}

super::method! {
    /// `_get_raw_access_token(self)`: return a scoped access token for the
    /// `raw` field. The token can be used with `ir_binary._find_record` to
    /// bypass access rights.
    pub async fn _get_raw_access_token(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        recs.ensure_one()?;
        // limited_field_access_token(self, "raw", scope="binary") -- the secret
        // is the `database.secret` config parameter (misc.hmac(env, ...))
        let secret = config_parameter_str(recs, "database.secret").await?;
        let record_id = recs
            .id()?
            .as_i64()
            .ok_or_else(|| OdooError::internal("limited_field_access_token needs a real record id"))?;
        let token = odoo_tools::misc::hash::limited_field_access_token(
            recs.model_name(),
            record_id,
            "raw",
            None,
            "binary",
            secret.as_bytes(),
        )?;
        Ok(Ret::Value(v!(token)))
    }
}

super::method! {
    /// `create_unique(self, vals_list)`: create one attachment per distinct
    /// content, reusing the existing attachment with the same checksum and
    /// mimetype when the current user may write on it.
    pub async fn create_unique(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_items = vals_value
            .as_slice()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("create_unique() expects a list of dicts of values"))?;
        let mut result = recs.browse(());
        for item in vals_items {
            let vals = item
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("create_unique() expects a list of dicts of values"))?;
            // `except ValueError: raise UserError("Attachment is not encoded in base64.")`
            let vals = match check_contents_impl(recs, vals).await {
                Ok(vals) => vals,
                Err(e) if !e.is_user_error() => {
                    return Err(OdooError::user("Attachment is not encoded in base64."));
                }
                Err(e) => return Err(e),
            };
            let raw = binary_content(vals.get("raw").unwrap_or(&Value::Null)).unwrap_or_default();
            let checksum = sha1_hex(raw);
            let mimetype = vals.get("mimetype").cloned().unwrap_or(Value::Null);
            // Create only if record does not already exist for checksum and mimetype;
            // only reuse the attachments the current user can write, as callers may
            // link new attachments to them (e.g. the resized variants of an image).
            let domain = v!([
                v!(["id", "!=", false]), // No implicit condition on res_field.
                v!(["checksum", "=", checksum]),
                v!(["mimetype", "=", mimetype]),
            ]);
            let existing = call_records(
                recs.sudo(true)
                    .call(
                        "search",
                        &[domain],
                        &vals! {"limit": 100, "order": "res_field nulls first, id"},
                    )
                    .await?,
                "search",
            )?;
            let existing = existing
                .with_env(recs.env().clone())
                .filtered_access("write")
                .await?
                .slice(0, Some(1));
            let to_add = if !existing.is_empty() {
                existing
            } else {
                call_records(
                    recs.call("create", &[Value::Array(vec![Value::Object(vals)])], &Object::new())
                        .await?,
                    "create",
                )?
            };
            result = result.concat([to_add])?;
        }
        Ok(Ret::Records(result))
    }
}

super::method! {
    /// `_generate_access_token(self)`: `str(uuid.uuid4())`.
    pub async fn _generate_access_token(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(uuid4())))
    }
}

super::method! {
    /// `action_get(self)`: open the attachments action window.
    pub async fn action_get(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ret = recs
            .model("ir.actions.act_window")
            .call("_for_xml_id", &[v!("base.action_attachment")], &Object::new())
            .await?;
        Ok(Ret::Value(call_value(ret, "ir.actions.act_window._for_xml_id")?))
    }
}

super::method! {
    /// `_get_serve_attachment(url, extra_domain=None, order=None)`: the
    /// attachment serving the given url, if any.
    pub async fn _get_serve_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let url: Value = p.get("url", Value::Null)?;
        let extra_domain: Option<Value> = p.opt("extra_domain")?;
        let order: Option<Value> = p.opt("order")?;
        p.done()?;
        let mut items = vec![v!(["type", "=", "binary"]), v!(["url", "=", url])];
        if let Some(extra) = extra_domain.as_ref().and_then(Value::as_slice) {
            items.extend(extra.iter().cloned());
        }
        let domain = Value::from_vec(items);
        let mut call_kwargs = Object::new();
        call_kwargs.insert("limit".to_string(), Value::Int(1));
        if order.as_ref().is_some_and(Value::is_truthy) {
            call_kwargs.insert("order".to_string(), order.unwrap_or(Value::Null));
        }
        let records = call_records(recs.call("search", &[domain], &call_kwargs).await?, "search")?;
        Ok(Ret::Records(records))
    }
}

super::method! {
    /// `regenerate_assets_bundles(self)`: delete the previous asset bundles
    /// attachments and flush the assets ormcache.
    pub async fn regenerate_assets_bundles(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let domain = v!([
            v!(["public", "=", true]),
            v!(["url", "=like", "/web/assets/%"]),
            v!(["res_model", "=", "ir.ui.view"]),
            v!(["res_id", "=", 0]),
            v!(["create_uid", "=", SUPERUSER_ID]),
        ]);
        let records = call_records(recs.call("search", &[domain], &Object::new()).await?, "search")?;
        records.call("unlink", &[], &Object::new()).await?;
        recs.env().transaction().invalidate_ormcache("assets");
        Ok(Ret::None)
    }
}

/// `_upload_file(file, create_vals)`: create an attachment out of a file.
///
/// The file is read in chunks to compute the checksum, file size, and
/// destination path. When it doesn't exist on the file-system yet or is not
/// seekable, it is saved in a temporary file in the
/// ``path/to/filestore/<dbname>/upload/`` folder. In all cases, the file is
/// hard-linked/copied to the correct place in the filestore and a new
/// attachment is created for that file.
pub(crate) async fn upload_file_impl(
    recs: &Records,
    file: &mut dyn UploadStream,
    create_vals: &mut Object,
) -> OdooResult<Records> {
    if create_vals.contains_key("raw") || create_vals.contains_key("db_datas") {
        return Err(OdooError::internal(
            "Cannot use neither 'raw' nor 'db_datas' with _upload_file.",
        ));
    }

    if storage(recs).await? == "db" {
        // self.create(dict(create_vals, raw=BinaryBytes(file.read())))
        let content =
            read_all(file).map_err(|e| OdooError::internal(format!("_upload_file reading: {e}")))?;
        let mut vals = create_vals.clone();
        vals.insert(
            "raw".to_string(),
            odoo_orm::fields_binary::binary_value(content, ""),
        );
        return call_records(
            recs.call("create", &[Value::Array(vec![Value::Object(vals)])], &Object::new())
                .await?,
            "create",
        );
    }

    // Check permissions first, so we don't read the entire file if
    // it is gonna fail.
    let model = create_vals.get("res_model").cloned().unwrap_or(Value::Null);
    let res_id = create_vals.get("res_id").cloned().unwrap_or(Value::Null);
    let model_and_ids: ModelIds = vec![(model, vec![res_id])];
    if !inaccessible_comodel_records(recs, &model_and_ids, "write")
        .await?
        .is_empty()
    {
        return Err(OdooError::access("Sorry, you are not allowed to access this document."));
    }

    // For os.link and _same_content, we need the file to be seekable and
    // accessible on the file-system. When it is not, we save it in a named
    // temporary file.
    let mut temp_file: Option<(std::fs::File, PathBuf)> = None;
    let src_path: PathBuf = match file
        .path()
        .filter(|path| {
            path.is_file()
                && std::fs::File::open(path).is_ok() // check we can read it
        })
        .map(Path::to_path_buf)
    {
        Some(path) => {
            file.seek_start()
                .map_err(|e| OdooError::internal(format!("_upload_file seeking: {e}")))?;
            path
        }
        None => {
            // not accessible/seekable: save it in a named temporary file
            let upload_dir = full_path(recs, "upload").await?;
            // os.mkdir(upload_dir, DIRECTORY_MODE) -- FileExistsError: pass
            if let Err(e) = std::fs::create_dir(&upload_dir) {
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(OdooError::internal(format!(
                        "_upload_file creating {}: {e}",
                        upload_dir.display()
                    )));
                }
            }
            let prefix = format!(
                "{}-{}-{}-",
                create_vals
                    .get("res_model")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                create_vals
                    .get("res_id")
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                recs.env().uid(),
            );
            let path = upload_dir.join(format!("{prefix}{}{FILE_SUFFIX_PART}", uuid4_hex16()));
            let created = std::fs::File::create(&path).map_err(|e| {
                OdooError::internal(format!("_upload_file creating {}: {e}", path.display()))
            })?;
            temp_file = Some((created, path.clone()));
            path
        }
    };

    // Read the file's content in chunks to compute its checksum, size and
    // destination file name. Save it in the temporary file if necessary.
    // Similar to `_compute_checksum`.
    let mut file_size: i64 = 0;
    let mut hasher = Sha1::new();
    loop {
        let chunk = file
            .read_chunk(DEFAULT_BUFFER_SIZE)
            .map_err(|e| OdooError::internal(format!("_upload_file reading: {e}")))?;
        if chunk.is_empty() {
            break;
        }
        hasher.update(&chunk);
        file_size += chunk.len() as i64;
        if let Some((temp, _)) = temp_file.as_mut() {
            temp.write_all(&chunk)
                .map_err(|e| OdooError::internal(format!("_upload_file writing: {e}")))?;
        }
    }
    if temp_file.is_some() {
        if let Some((temp, _)) = temp_file.as_mut() {
            temp.flush().map_err(|e| OdooError::internal(format!("_upload_file flushing: {e}")))?;
        }
    }
    // reset the position to the beginning to save the data
    file.seek_start()
        .map_err(|e| OdooError::internal(format!("_upload_file seeking: {e}")))?;

    let checksum = {
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(40);
        for byte in digest {
            hex.push_str(&format!("{byte:02x}"));
        }
        hex
    };
    let store_fname = file_fname(&checksum);
    let mut computed_fields = Object::new();
    computed_fields.insert("file_size".to_string(), Value::Int(file_size));
    computed_fields.insert("checksum".to_string(), Value::from(checksum.as_str()));
    computed_fields.insert("store_fname".to_string(), Value::from(store_fname.as_str()));
    if !create_vals.contains_key("mimetype") {
        let mimetype =
            odoo_tools::mimetypes::guess_file_mimetype(&src_path, "").unwrap_or_default();
        computed_fields.insert("mimetype".to_string(), Value::from(mimetype));
    }

    // The order of the next lines matters for _gc_file_store. It
    // MUST be create => _mark_for_gc => link => commit/rollback.
    // Similar to `_file_write`.
    for (key, value) in computed_fields {
        create_vals.insert(key, value);
    }
    let attach = call_records(
        recs.with_context(vals! {"ir_attachment_from_stream": Value::from(CREATE_FROM_STREAM_FLAG)})
            .call(
                "create",
                &[Value::Array(vec![Value::Object(create_vals.clone())])],
                &Object::new(),
            )
            .await?,
        "create",
    )?
    .with_env(recs.env().clone());
    // self._file_write(computed_fields['store_fname'], file_upload or file)
    match temp_file.as_ref().map(|(_, path)| path.as_path()).or(file.path()) {
        Some(path) => {
            file_write_impl(recs, &store_fname, FileSource::Path(path)).await?;
        }
        None => {
            // a stream without a path is copied to the filestore
            let content =
                read_all(file).map_err(|e| OdooError::internal(format!("_upload_file reading: {e}")))?;
            file_write_impl(recs, &store_fname, FileSource::Bytes(&content)).await?;
        }
    }
    // the NamedTemporaryFile of the Python is deleted on close
    if let Some((_, path)) = temp_file {
        let _ = std::fs::remove_file(path);
    }

    let raw = attach.get("raw").await?;
    let mimetype = attach.get("mimetype").await?;
    let index = index_content(
        binary_content(&raw).unwrap_or_default(),
        mimetype.as_str().unwrap_or_default(),
    );
    attach
        .set("index_content", index.map(Value::from).unwrap_or(Value::Null))
        .await?;
    Ok(attach)
}

super::method! {
    /// `_upload_file(self, file, create_vals)`: create an attachment out of a
    /// file. The port takes ``file`` as a binary value (the Rust
    /// [`UploadStream`] shape is [`upload_file_impl`], for the controllers
    /// holding a real file).
    pub async fn _upload_file(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let file: Value = p.get("file", Value::Null)?;
        let create_vals: Object = p
            .get::<Value>("create_vals", Value::Null)?
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_upload_file() expects a dict of values"))?;
        p.done()?;
        let content = binary_content(&file).unwrap_or_default().to_vec();
        let mut stream = std::io::Cursor::new(content);
        let mut create_vals = create_vals;
        let attach = upload_file_impl(recs, &mut stream, &mut create_vals).await?;
        Ok(Ret::Records(attach))
    }
}

super::method! {
    /// `_to_http_stream(self)`: create a `odoo.http.Stream` from an
    /// ir.attachment record. The stream travels as an object token
    /// ([`odoo::tokens::to_token`]); the caller takes it back with
    /// `odoo::tokens::from_token::<Stream>` (docs/ORM_DESIGN.md §11).
    pub async fn _to_http_stream(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        recs.ensure_one()?;
        let mimetype = recs.get("mimetype").await?;
        let name = recs.get("name").await?;
        let checksum = recs.get("checksum").await?;
        let public_flag = recs.get("public").await?;
        let store_fname = recs.get("store_fname").await?;
        let url = recs.get("url").await?;
        let write_date = recs.get("write_date").await?;

        // kw = dict(mimetype=self.mimetype, download_name=self.name,
        //            etag=self.checksum,
        //            public=self.public or self.env.user._is_public())
        let is_public = user_is_public(recs).await?;
        let public = public_flag.is_truthy() || is_public;
        let mimetype = mimetype.as_str().map(str::to_string).filter(|mimetype| !mimetype.is_empty());
        let download_name = name.as_str().map(str::to_string).filter(|name| !name.is_empty());
        // an unset checksum reads as the `etag=True` default (computed from
        // the content)
        let etag = match checksum.as_str() {
            Some(checksum) if !checksum.is_empty() => StreamEtag::Value(checksum.to_string()),
            _ => StreamEtag::Auto,
        };

        // if self.store_fname and (path := self._full_path(self.store_fname)):
        //     try: stat = os.stat(path); return Stream(**kw, type='path', ...)
        //     except OSError: pass
        let mut from_store: Option<Stream> = None;
        if store_fname.is_truthy() {
            if let Ok(path) = full_path(recs, store_fname.as_str().unwrap_or_default()).await {
                if !path.as_os_str().is_empty() {
                    if let Ok(stat) = std::fs::metadata(&path) {
                        // last_modified=stat.st_mtime; the port's Stream carries
                        // the datetime, like `Stream::from_path`
                        let last_modified = stat
                            .modified()
                            .ok()
                            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                            .and_then(|duration| chrono::DateTime::from_timestamp(duration.as_secs() as i64, 0))
                            .map(|datetime| datetime.naive_utc());
                        from_store = Some(Stream {
                            type_: StreamType::Path,
                            path: Some(path),
                            mimetype: mimetype.clone(),
                            download_name: download_name.clone(),
                            etag: etag.clone(),
                            last_modified,
                            size: Some(stat.len()),
                            public,
                            conditional: true,
                            ..Default::default()
                        });
                    }
                }
            }
        }
        let stream = if let Some(stream) = from_store {
            stream
        } else if url.is_truthy() {
            // elif self.url: return Stream(type='url', url=self.url, **kw).
            // `Stream::new` runs the addon-file shortcut of the constructor:
            // when the URL targets a static file, every attribute of the
            // returned path stream replaces the kw (`__dict__.update`), else
            // the kw applies to the URL stream.
            let url = url.as_str().unwrap_or_default().to_string();
            let candidate = Stream::new(StreamType::Url, None, None, Some(url))?;
            if candidate.type_ == StreamType::Url {
                Stream { mimetype, download_name, etag, public, conditional: true, ..candidate }
            } else {
                candidate
            }
        } else {
            // data = self.raw.content
            let raw = recs.get("raw").await?;
            let data = binary_content(&raw).unwrap_or_default().to_vec();
            let size = data.len();
            Stream {
                type_: StreamType::Data,
                data: Some(data),
                mimetype,
                download_name,
                etag,
                last_modified: write_date.as_datetime(),
                size: Some(size as u64),
                public,
                conditional: true,
                ..Default::default()
            }
        };
        Ok(Ret::Value(odoo::tokens::to_token(stream)))
    }
}

super::method! {
    /// `_is_remote_source(self)`: whether the attachment is a remote url
    /// without local content.
    pub async fn _is_remote_source(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        recs.ensure_one()?;
        let url = recs.get("url").await?;
        let file_size = recs.get("file_size").await?;
        let url = url.as_str().unwrap_or_default();
        let remote = !url.is_empty()
            && !file_size.is_truthy()
            && (url.starts_with("http://") || url.starts_with("https://") || url.starts_with("ftp://"));
        Ok(Ret::Value(Value::Bool(remote)))
    }
}

super::method! {
    /// `_can_return_content(self, field_name=None, access_token=None)`:
    /// whether the content may be served to the current user.
    pub async fn _can_return_content(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _field_name: Option<Value> = p.opt("field_name")?;
        let access_token: Option<String> = p.opt("access_token")?;
        p.done()?;
        let attachment_sudo = recs.sudo(true).with_context(vals! {"prefetch_fields": false});
        if let Some(access_token) = access_token.filter(|token| !token.is_empty()) {
            let stored = attachment_sudo
                .get("access_token")
                .await?
                .as_str()
                .unwrap_or_default()
                .to_string();
            if !odoo_tools::misc::hash::consteq_str(&stored, &access_token) {
                return Err(OdooError::access("Invalid access token"));
            }
            return Ok(Ret::Value(Value::Bool(true)));
        }
        if attachment_sudo.get("public").await?.is_truthy() {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        if user_is_portal(recs).await? {
            // Check the read access on the record linked to the attachment
            // eg: Allow to download an attachment on a task from /my/tasks/task_id
            recs.check_access("read").await?;
            return Ok(Ret::Value(Value::Bool(true)));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

super::method! {
    /// `_migrate_remote_to_local(self)`: refuse to migrate a remote
    /// attachment.
    pub async fn _migrate_remote_to_local(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let type_ = recs.get("type").await?;
        if type_.as_str() == Some("binary") {
            return Ok(Ret::None);
        }
        if type_.as_str() == Some("url") {
            let id = recs.id()?.as_i64().map(Value::Int).unwrap_or(Value::Null);
            return Err(OdooError::validation(format!(
                "URL attachment ({id}) shouldn't be migrated to local."
            )));
        }
        Ok(Ret::None)
    }
}

/// `self.env.user._is_portal()`, shared with the access module.
async fn user_is_portal(recs: &Records) -> OdooResult<bool> {
    Ok(call_value(
        recs.env().user().call("_is_portal", &[], &Object::new()).await?,
        "res.users._is_portal",
    )?
    .is_truthy())
}

/// `self.env.user._is_public()`, the `public` fallback of `_to_http_stream`.
async fn user_is_public(recs: &Records) -> OdooResult<bool> {
    Ok(call_value(
        recs.env().user().call("_is_public", &[], &Object::new()).await?,
        "res.users._is_public",
    )?
    .is_truthy())
}

/// The methods of this module, in the Python file order.
pub fn methods() -> Vec<Method> {
    vec![
        Method::new("_compute_res_name", _compute_res_name),
        Method::new("_default_company_id", _default_company_id).model(),
        Method::new("write", write),
        Method::new("copy_data", copy_data),
        Method::new("unlink", unlink),
        Method::new("create", create).create_multi(),
        Method::new("_post_add_create", _post_add_create),
        Method::new("generate_access_token", generate_access_token),
        Method::new("_get_raw_access_token", _get_raw_access_token),
        Method::new("create_unique", create_unique).model(),
        Method::new("_generate_access_token", _generate_access_token),
        Method::new("action_get", action_get).model(),
        Method::new("_get_serve_attachment", _get_serve_attachment).model(),
        Method::new("regenerate_assets_bundles", regenerate_assets_bundles).model(),
        Method::new("_upload_file", _upload_file),
        Method::new("_to_http_stream", _to_http_stream),
        Method::new("_is_remote_source", _is_remote_source),
        Method::new("_can_return_content", _can_return_content),
        Method::new("_migrate_remote_to_local", _migrate_remote_to_local),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `_is_remote_source` url prefixes, without the database (the pure
    /// shape of ir_attachment.py:1224-1226).
    #[test]
    fn test_remote_url_prefixes() {
        let remote = |url: &str, file_size: i64| {
            !url.is_empty()
                && file_size == 0
                && (url.starts_with("http://") || url.starts_with("https://") || url.starts_with("ftp://"))
        };
        assert!(remote("http://example.org/x.js", 0));
        assert!(remote("https://example.org/x.js", 0));
        assert!(remote("ftp://example.org/x.js", 0));
        assert!(!remote("/web/assets/%", 0));
        assert!(!remote("http://example.org/x.js", 12));
        assert!(!remote("", 0));
    }

    /// `read_up_to` and `read_all` (the `file.read(size)` of the streams).
    #[test]
    fn test_read_up_to() {
        let data: Vec<u8> = (0..100u8).collect();
        let mut cursor = std::io::Cursor::new(data);
        assert_eq!(read_up_to(&mut cursor, 40).unwrap().len(), 40);
        assert_eq!(read_up_to(&mut cursor, 40).unwrap().len(), 40);
        assert_eq!(read_up_to(&mut cursor, 40).unwrap().len(), 20);
        assert_eq!(read_up_to(&mut cursor, 40).unwrap().len(), 0);

        let data: Vec<u8> = (0..DEFAULT_BUFFER_SIZE * 2 + 3).map(|i| i as u8).collect();
        let mut cursor = std::io::Cursor::new(data);
        let all = read_all(&mut cursor).unwrap();
        assert_eq!(all.len(), DEFAULT_BUFFER_SIZE * 2 + 3);
    }

    /// The `UploadStream` impls: a file-backed stream reports its path, an
    /// in-memory cursor does not (the `getattr(file, 'name', None)` shape).
    #[test]
    fn test_upload_stream_path() {
        let root = super::super::temp_dir("crud_stream");
        let path = root.join("upload.bin");
        std::fs::write(&path, b"file data").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let mut named = NamedUploadFile { file, name: path };
        assert!(named.path().is_some());
        assert_eq!(named.read_chunk(4).unwrap(), b"file");
        named.seek_start().unwrap();
        assert_eq!(named.read_chunk(100).unwrap(), b"file data");

        let mut cursor = std::io::Cursor::new(b"mem".to_vec());
        assert!(cursor.path().is_none());
        assert_eq!(cursor.read_chunk(2).unwrap(), b"me");
        cursor.seek_start().unwrap();
        assert_eq!(cursor.read_chunk(100).unwrap(), b"mem");
    }
}
