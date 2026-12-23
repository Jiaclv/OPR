//! Port of `odoo/addons/base/models/ir_binary.py` (unit base-mixins).

use std::sync::Arc;

use chrono::NaiveDateTime;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldType;
use odoo_orm::fields_binary::{binary_content, binary_is_truthy, is_attachment};
use odoo_orm::method::Method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;
use odoo_http::stream::{Stream, StreamEtag, StreamType};
use odoo_tools::binary::{BinaryBytes, BinaryValue};
use odoo_tools::send_file::{parse_date, parse_etags, SendFileRequest};

/// The placeholder used when no path is given (`DEFAULT_PLACEHOLDER_PATH`).
pub const DEFAULT_PLACEHOLDER_PATH: &str = "web/static/img/placeholder.png";

/// The `common_fields` tuple of `_get_filename_from_record`: a field named
/// `name` or ending with one of these is read as a filename with the user's
/// access rights first.
pub const COMMON_FILENAME_FIELDS: [&str; 4] = ["filename", "_name", "_fname", "_file"];

/// `_get_filename_from_record`'s condition, factored out of the method (it
/// needs a record to run): `field_name == 'name' or
/// field_name.endswith(common_fields)`.
pub fn matches_common_filename_field(field_name: &str) -> bool {
    field_name == "name" || COMMON_FILENAME_FIELDS.iter().any(|suffix| field_name.ends_with(suffix))
}

/// The `database.secret` config parameter: the hmac key the Python
/// `tools.misc.hmac(env, ...)` reads from the environment. The port fetches it
/// through the ORM like the Python helper does.
pub(super) async fn database_secret(recs: &Records) -> OdooResult<String> {
    let ret = recs
        .model("ir.config_parameter")
        .sudo(true)
        .call("get_param", &[v!("database.secret")], &Object::new())
        .await?;
    match ret {
        Ret::Value(value) => Ok(value.as_str().unwrap_or_default().to_string()),
        _ => Err(OdooError::internal("ir.config_parameter.get_param did not return a value")),
    }
}

// ---------------------------------------------------------------------------
// The calling convention of the `record` argument
// ---------------------------------------------------------------------------

/// The value standing for a recordset argument of the `ir.binary` methods: the
/// `(model_name, ids)` pair. A `Records` cannot travel through
/// `Records::call` (docs/ORM_DESIGN.md §14); the model methods re-browse the
/// pair on the environment of the call, so a caller that passed a
/// `with_context`-ed record in Python applies that context on the recordset
/// it calls the method with (the context of `record.env` is what the bodies
/// read, e.g. `download_attachments`).
pub fn record_arg(record: &Records) -> OdooResult<Value> {
    Ok(v!([record.model_name(), Value::from_vec(record.int_ids()?)]))
}

/// [`record_arg`] back into a recordset.
fn record_from_value(recs: &Records, value: &Value) -> OdooResult<Records> {
    let items = value.as_slice().ok_or_else(|| {
        OdooError::internal(format!("expected a (model, ids) record argument, got {}", value.py_repr()))
    })?;
    let model = items
        .first()
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("the record argument has no model name"))?;
    let ids = items
        .get(1)
        .and_then(Value::to_ids)
        .ok_or_else(|| OdooError::internal("the record argument has no ids"))?;
    Ok(recs.env().model(model).browse(ids))
}

/// The `Value` of a call result (`Ret` → `Value`).
fn call_value_ret(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Err(OdooError::internal(format!("{what} did not return a value"))),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The `Stream` behind an object token (`odoo::tokens::to_token` on the model
/// side of the Stream-returning methods).
fn stream_from_token(value: &Value, what: &str) -> OdooResult<Stream> {
    odoo::tokens::from_token::<Stream>(value)
        .map(|stream| (*stream).clone())
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a Stream token")))
}

/// `self.env.user._is_public()`, the `public` fallback of the streams.
async fn user_is_public(record: &Records) -> OdooResult<bool> {
    let ret = record.env().user().call("_is_public", &[], &Object::new()).await?;
    Ok(call_value_ret(ret, "res.users._is_public")?.is_truthy())
}

/// `mimetypes.guess_extension(mimetype)`: the canonical extension of a
/// mimetype, with a leading dot (`''` when unknown). The same `mime_guess`
/// lookup as `odoo_tools::mimetypes::_guess_extension`, which is private.
fn guess_extension(mimetype: Option<&str>) -> String {
    mimetype
        .and_then(mime_guess::get_mime_extensions_str)
        .and_then(|extensions| extensions.first().copied())
        .map(|extension| format!(".{extension}"))
        .unwrap_or_default()
}

/// The `field_def.type` of a `FieldDef`, as the Python field types are named
/// (the same mapping as `ir_qweb_2::rendering::field_type_name`, kept local to
/// this module).
fn field_type_name(ty: &FieldType) -> &'static str {
    match ty {
        FieldType::Id => "id",
        FieldType::Json => "json",
        FieldType::Boolean => "boolean",
        FieldType::Integer => "integer",
        FieldType::Float => "float",
        FieldType::Monetary => "monetary",
        FieldType::Char => "char",
        FieldType::Text => "text",
        FieldType::Html => "html",
        FieldType::Selection => "selection",
        FieldType::Date => "date",
        FieldType::Datetime => "datetime",
        FieldType::Many2one => "many2one",
        FieldType::Many2many => "many2many",
        FieldType::One2many => "one2many",
        FieldType::Many2oneReference => "many2one_reference",
        FieldType::Reference => "reference",
        FieldType::Properties => "properties",
        FieldType::PropertiesDefinition => "properties_definition",
        FieldType::Binary => "binary",
        FieldType::Image => "image",
    }
}

/// The download-name post-processing of `_get_stream_from`
/// (ir_binary.py:177-180): the newlines become underscores, the extension is
/// kept (or guessed from the mimetype) and the stem is truncated to 100
/// characters.
fn finalize_download_name(download_name: &str, mimetype: Option<&str>) -> String {
    let download_name = download_name.replace('\n', "_").replace('\r', "_");
    let ext = odoo_tools::mimetypes::get_extension(&download_name);
    let stem: String =
        download_name.strip_suffix(&ext).unwrap_or(&download_name).chars().take(100).collect();
    let ext = if ext.is_empty() { guess_extension(mimetype) } else { ext };
    format!("{stem}{ext}")
}

/// `werkzeug.http.is_resource_modified(environ, etag=..., last_modified=...)`
/// (with the default `ignore_if_range=True`): whether the resource was
/// modified compared to the `If-Modified-Since` / `If-None-Match` /
/// `If-Match` headers of the request. The pieces are the public helpers of
/// `odoo_tools::send_file`; only `unquote_etag` is inlined here.
fn is_resource_modified(
    environ: &SendFileRequest,
    etag: Option<&str>,
    last_modified: Option<NaiveDateTime>,
) -> bool {
    let mut unmodified = false;
    let modified_since = parse_date(environ.if_modified_since.as_deref());
    if let (Some(modified_since), Some(last_modified)) = (modified_since, last_modified) {
        if last_modified <= modified_since {
            unmodified = true;
        }
    }
    if let Some(etag) = etag.filter(|etag| !etag.is_empty()) {
        // unquote_etag: the `W/` weakness marker and the quotes are dropped
        let tag = etag.strip_prefix("W/").or_else(|| etag.strip_prefix("w/")).unwrap_or(etag);
        let tag = if tag.starts_with('"') && tag.ends_with('"') && tag.len() >= 2 {
            &tag[1..tag.len() - 1]
        } else {
            tag
        };
        // "A recipient MUST use the weak comparison function when comparing
        // entity-tags for If-None-Match"
        let if_none_match = parse_etags(environ.if_none_match.as_deref());
        if !if_none_match.is_empty() {
            unmodified = if_none_match.contains_weak(tag);
        }
        // "Origin server MUST use the strong comparison function when
        // comparing entity-tags for If-Match"
        let if_match = parse_etags(environ.if_match.as_deref());
        if !if_match.is_empty() {
            unmodified = !if_match.is_strong(tag);
        }
    }
    !unmodified
}

// ---------------------------------------------------------------------------
// The method bodies (`self` is the `ir.binary` recordset ``recs``; the
// ``record`` arguments re-browsed from [`record_arg`])
// ---------------------------------------------------------------------------

/// `ir.attachment._to_http_stream()` through the model chain: the registered
/// method answers an object token, taken back here.
async fn attachment_to_http_stream(attachment: &Records) -> OdooResult<Stream> {
    let ret = attachment.call("_to_http_stream", &[], &Object::new()).await?;
    let value = call_value_ret(ret, "ir.attachment._to_http_stream")?;
    stream_from_token(&value, "ir.attachment._to_http_stream")
}

/// `_record_to_stream(self, record, field_name)`: low level method
/// responsible for the actual conversion from a model record to a stream.
async fn record_to_stream(_recs: &Records, record: &Records, field_name: &str) -> OdooResult<Stream> {
    if record.model_name() == "ir.attachment" && (field_name == "raw" || field_name == "db_datas") {
        return attachment_to_http_stream(record).await;
    }

    let value = record.get(field_name).await?;
    let class = record.env().registry().get_model(record.model_name())?;
    let field_def = class.get_field(field_name)?;

    if binary_is_truthy(&value) && is_attachment(field_def) {
        // `isinstance(value, BinaryValueAttachment)`: the port's cache value is
        // the content itself (`fields_binary::read`), so the attachment record
        // is looked up like the Python else branch does.
        let domain = v!([
            v!(["res_model", "=", record.model_name()]),
            v!(["res_id", "=", record.id()?.to_value()]),
            v!(["res_field", "=", field_name]),
        ]);
        let field_attachment =
            record.model("ir.attachment").sudo(true).search(&domain, 0, Some(1), None).await?;
        if field_attachment.is_empty() {
            return Err(OdooError::missing("The related attachment does not exist."));
        }
        return attachment_to_http_stream(&field_attachment).await;
    }

    let data = binary_content(&value).unwrap_or_default().to_vec();
    let size = data.len();
    // etag=value.checksum (the checksum property of the binary value)
    let etag = BinaryBytes::new(data.clone(), "").checksum();
    let last_modified = if class.log_access() { record.get("write_date").await?.as_datetime() } else { None };
    Ok(Stream {
        type_: StreamType::Data,
        data: Some(data),
        etag: StreamEtag::Value(etag),
        last_modified,
        size: Some(size as u64),
        public: user_is_public(record).await?, // good enough
        conditional: true,
        ..Default::default()
    })
}

/// `_get_filename_from_record(self, record, field_name)`: the download name
/// taken from the record.
async fn get_filename_from_record(record: &Records, field_name: &str) -> OdooResult<Value> {
    if matches_common_filename_field(field_name) {
        return Ok(record.get(field_name).await?);
    }
    // Try with the user's access rights
    match record.sudo(false).get(field_name).await {
        Ok(value) => return Ok(value),
        Err(exc) if matches!(exc, OdooError::AccessError(_)) => {}
        Err(exc) => return Err(exc),
    }
    Ok(Value::Bool(false))
}

/// `_get_stream_from(self, record, field_name='raw', filename=None,
/// filename_field='name', mimetype=None,
/// default_mimetype='application/octet-stream')`: create a
/// `odoo.http.Stream` from a record's binary field.
#[allow(clippy::too_many_arguments)]
async fn get_stream_from(
    recs: &Records,
    record: &Records,
    field_name: &str,
    filename: Option<String>,
    filename_field: &str,
    mimetype: Option<String>,
    default_mimetype: &str,
) -> OdooResult<Stream> {
    // `if filename:` / `if mimetype:`: the Python falsy values (None and '')
    // read as unset
    let filename = filename.filter(|filename| !filename.is_empty());
    let mimetype = mimetype.filter(|mimetype| !mimetype.is_empty());
    // try: record.ensure_one() except ValueError: raise UserError(...)
    if record.len() != 1 {
        return Err(OdooError::user(format!("Expected singleton: {record}")));
    }
    let class = record.env().registry().get_model(record.model_name())?;
    let field_def = match class.get_field(field_name) {
        Ok(field_def) => field_def,
        Err(_) => {
            return Err(OdooError::user(format!("Record has no field \u{201c}{field_name}\u{201d}")))
        }
    };
    // `field_def.type != 'binary'`: the Image fields are binary too
    // (`tools.image.Image` subclasses Binary with type='binary'; the port
    // models them as `FieldType::Image`).
    if !matches!(field_def.ty, FieldType::Binary | FieldType::Image) {
        return Err(OdooError::user(format!(
            "Field \u{201c}{}.{}\u{201d} is type \u{201c}{}\u{201d} but \
             it is only possible to stream Binary or Image fields.",
            record.model_name(),
            field_name,
            field_type_name(&field_def.ty),
        )));
    }

    // stream = self._record_to_stream(record, field_name) -- through the
    // model chain, so the addons overrides are honoured
    let ret = recs
        .call("_record_to_stream", &[record_arg(record)?, v!(field_name)], &Object::new())
        .await?;
    let mut stream = stream_from_token(&call_value_ret(ret, "ir.binary._record_to_stream")?, "ir.binary._record_to_stream")?;

    if matches!(stream.type_, StreamType::Data | StreamType::Path) {
        if let Some(mimetype) = mimetype {
            stream.mimetype = Some(mimetype);
        } else if stream.mimetype.as_deref().map(str::is_empty).unwrap_or(true) {
            stream.mimetype = Some(match stream.type_ {
                StreamType::Data => odoo_tools::mimetypes::guess_mimetype(
                    stream.data.as_deref().unwrap_or_default(),
                    default_mimetype,
                ),
                _ => odoo_tools::mimetypes::guess_file_mimetype(
                    stream.path.as_deref().unwrap_or_else(|| std::path::Path::new("")),
                    default_mimetype,
                )
                .unwrap_or_else(|_| default_mimetype.to_string()),
            });
        }

        if let Some(filename) = filename {
            stream.download_name = Some(filename);
        } else if class.fields.contains_key(filename_field) {
            let filename_value = get_filename_from_record(record, filename_field).await?;
            stream.download_name = filename_value
                .as_str()
                .map(str::to_string)
                .filter(|name| !name.is_empty());
        }

        if stream.download_name.as_deref().map(str::is_empty).unwrap_or(true) {
            let record_id = match record.id()? {
                odoo_orm::prelude::Id::Db(id) => id.to_string(),
                odoo_orm::prelude::Id::New(new_id) => format!("{new_id}"),
            };
            stream.download_name = Some(format!("{}-{}-{}", class.table(), record_id, field_name));
        }

        let download_name =
            finalize_download_name(stream.download_name.as_deref().unwrap_or_default(), stream.mimetype.as_deref());
        stream.download_name = Some(download_name);
    }

    Ok(stream)
}

/// `_get_image_stream_from(self, record, field_name='raw', filename=None,
/// filename_field='name', mimetype=None,
/// default_mimetype='application/octet-stream', placeholder=None, width=0,
/// height=0, crop=False, quality=0)`: create a `odoo.http.Stream` from a
/// record's binary field, equivalent of `_get_stream_from` but for images.
#[allow(clippy::too_many_arguments)]
async fn get_image_stream_from(
    recs: &Records,
    record: &Records,
    field_name: &str,
    filename: Option<String>,
    filename_field: &str,
    mimetype: Option<String>,
    default_mimetype: &str,
    placeholder: Option<String>,
    mut width: i64,
    mut height: i64,
    crop: &Value,
    quality: i64,
) -> OdooResult<Stream> {
    // stream = self._get_stream_from(record=record, ...)
    let kwargs = vals! {
        "field_name": field_name,
        "filename": filename.map(Value::from).unwrap_or(null),
        "filename_field": filename_field,
        "mimetype": mimetype.map(Value::from).unwrap_or(null),
        "default_mimetype": default_mimetype,
    };
    let mut stream: Option<Stream> = match recs.call("_get_stream_from", &[record_arg(record)?], &kwargs).await {
        Ok(ret) => Some(stream_from_token(
            &call_value_ret(ret, "ir.binary._get_stream_from")?,
            "ir.binary._get_stream_from",
        )?),
        Err(exc) if exc.is_user_error() => {
            // except UserError:
            //     if record.env.context.get('download_attachments'): raise
            if record.env().context().get("download_attachments").is_some_and(Value::is_truthy) {
                return Err(exc);
            }
            None
        }
        Err(exc) => return Err(exc),
    };

    // if not stream or stream.size == 0:
    if stream.as_ref().map(|stream| stream.size.unwrap_or(0) == 0).unwrap_or(true) {
        let placeholder = match placeholder.filter(|placeholder| !placeholder.is_empty()) {
            Some(placeholder) => placeholder,
            None => {
                // placeholder = record._get_placeholder_filename(field_name)
                let value = record
                    .call("_get_placeholder_filename", &[v!(field_name)], &Object::new())
                    .await?;
                let value = call_value_ret(value, "_get_placeholder_filename")?;
                value.as_str().map(str::to_string).filter(|name| !name.is_empty()).unwrap_or_default()
            }
        };
        let ret = recs.call("_get_placeholder_stream", &[v!(placeholder)], &Object::new()).await?;
        stream = Some(stream_from_token(
            &call_value_ret(ret, "ir.binary._get_placeholder_stream")?,
            "ir.binary._get_placeholder_stream",
        )?);
    }
    let mut stream = stream.expect("a stream was built above");

    if stream.type_ == StreamType::Url {
        return Ok(stream); // Rezising an external URL is not supported
    }
    if !stream.mimetype.as_deref().is_some_and(|mimetype| mimetype.starts_with("image/")) {
        stream.mimetype = Some("application/octet-stream".to_string());
    }

    if (width, height) == (0, 0) {
        let (w, h) = odoo_tools::image::image_guess_size_from_field_name(field_name);
        width = w as i64;
        height = h as i64;
    }

    // if isinstance(stream.etag, str): the port's etag is always a string
    // when explicit
    if let StreamEtag::Value(etag) = &stream.etag {
        stream.etag = StreamEtag::Value(format!(
            "{etag}-{width}x{height}-crop={}-quality={quality}",
            crop.to_string(),
        ));
    }
    // `isinstance(stream.last_modified, (int, float))`: the port's Stream
    // always carries a datetime (its constructors convert the timestamps),
    // so the float branch has no equivalent here.
    let modified = is_resource_modified(
        &odoo_http::root::request().httprequest().send_file_request(),
        match &stream.etag {
            StreamEtag::Value(etag) => Some(etag.as_str()),
            StreamEtag::Auto => None,
        },
        stream.last_modified,
    );

    if modified && (width != 0 || height != 0 || crop.is_truthy()) {
        if stream.type_ == StreamType::Path {
            stream.data = Some(stream.read()?);
            stream.type_ = StreamType::Data;
            stream.path = None;
        }
        let data = stream.data.clone().unwrap_or_default();
        // `image_process(stream.data, size=(width, height), crop=crop,
        // quality=quality)`: the other arguments keep their Python defaults.
        // The crop value keeps the Python truthiness quirk: a non-empty
        // string that is not "top"/"bottom" (even "false") crops centered.
        let crop_argument = match crop {
            Value::Str(text) => text.as_str(),
            Value::Bool(true) => "center",
            _ => "",
        };
        let processed = odoo_tools::image::image_process(
            &data,
            (width.max(0) as u32, height.max(0) as u32),
            false,
            quality.clamp(0, 255) as u8,
            false,
            crop_argument,
            None,
            "",
            0,
        )?;
        stream.data = Some(processed.unwrap_or_default());
        stream.size = Some(stream.data.as_ref().map(|data| data.len()).unwrap_or_default() as u64);
    }

    Ok(stream)
}

/// `_get_placeholder_stream(self, path='')`: a `odoo.http.Stream` over the
/// placeholder image file.
fn placeholder_stream(path: &str) -> OdooResult<Stream> {
    let path = if path.is_empty() { DEFAULT_PLACEHOLDER_PATH } else { path };
    Stream::from_path(path, &[".png", ".jpg"], false)
}

/// `ir.binary` (a `models.AbstractModel`): file streaming helper model for
/// controllers.
pub struct IrBinary;

impl ModelDef for IrBinary {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.binary")
            .abstract_()
            .description("File streaming helper model for controllers")
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_find_record", _find_record),
            Method::new("_record_to_stream", _record_to_stream),
            Method::new("_get_filename_from_record", _get_filename_from_record),
            Method::new("_get_stream_from", _get_stream_from),
            Method::new("_get_image_stream_from", _get_image_stream_from),
            Method::new("_get_placeholder_stream", _get_placeholder_stream),
            Method::new("_placeholder", _placeholder),
        ]
    }
}

odoo_orm::method! {
    /// `_find_record(self, xmlid=None, res_model='ir.attachment', res_id=None,
    /// access_token=None, field=None)`: find and return a record either using
    /// an xmlid either a model+id pair. This method is an helper for the
    /// ``/web/content`` and ``/web/image`` controllers and should not be used
    /// in other contextes.
    ///
    /// :param xmlid: xmlid of the record
    /// :param res_model: model of the record, ir.attachment by default.
    /// :param res_id: id of the record
    /// :param access_token: access token to use instead of the access rights
    ///     and access rules.
    /// :param field: image field name to check the access to
    /// :returns: single record
    /// :raises MissingError: when no record was found.
    async fn _find_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xmlid: Option<String> = p.opt("xmlid")?;
        let res_model: String = p.get("res_model", "ir.attachment".to_string())?;
        let res_id: Option<i64> = p.opt("res_id")?;
        let access_token: Option<String> = p.opt("access_token")?;
        let field: Option<String> = p.opt("field")?;
        p.done()?;

        let record = if xmlid.as_deref().is_some_and(|xmlid| !xmlid.is_empty()) {
            // Python: `self.env.ref(xmlid, False)`
            recs.env().ref_(xmlid.as_deref().unwrap_or_default(), false).await?
        } else {
            match res_id {
                // Python: `self.env[res_model].browse(res_id).exists()`
                Some(res_id) if recs.env().contains_model(&res_model) => {
                    Some(recs.env().model(&res_model).browse(res_id).exists().await?)
                }
                _ => None,
            }
        };
        let Some(record) = record.filter(|record| !record.is_empty()) else {
            // Python interpolates the builtin `id` by mistake (`res_id=id`);
            // the port formats res_id, the argument the message documents
            return Err(OdooError::missing(format!(
                "No record found for xmlid={xmlid:?}, res_model={res_model:?}, id={res_id:?}"
            )));
        };

        if access_token.as_deref().is_some_and(|token| !token.is_empty()) {
            // Python: `verify_limited_field_access_token(record, field,
            // access_token, scope="binary")` -- the port passes the record as
            // (name, id) and reads the hmac secret like tools.misc.hmac does
            let secret = database_secret(recs).await?;
            let record_id = record.int_ids()?[0];
            let valid = odoo_tools::misc::verify_limited_field_access_token(
                record.model_name(),
                record_id,
                field.as_deref().unwrap_or_default(),
                access_token.as_deref().unwrap_or_default(),
                "binary",
                secret.as_bytes(),
            )?;
            if valid {
                return Ok(Ret::Records(record.sudo(true)));
            }
        }
        if record.can_return_content(field.as_deref(), access_token.as_deref())? {
            return Ok(Ret::Records(record.sudo(true)));
        }
        record.check_access("read").await?;
        Ok(Ret::Records(record))
    }
}

odoo_orm::method! {
    /// `_record_to_stream(self, record, field_name)`: low level method
    /// responsible for the actual conversion from a model record to a stream.
    /// This method is an extensible hook for other modules. It is not meant to
    /// be directly called from outside or the ir.binary model.
    ///
    /// :param record: the record where to load the data from.
    /// :param field_name: the binary field where to load the data
    ///     from.
    ///
    /// The ``record`` argument travels as the [`record_arg`] `(model, ids)`
    /// pair; the answer is the `odoo.http.Stream` as an object token.
    async fn _record_to_stream(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        let record = record_from_value(recs, &record_value)?;
        let stream = record_to_stream(recs, &record, &field_name).await?;
        Ok(Ret::Value(odoo::tokens::to_token(stream)))
    }
}

odoo_orm::method! {
    /// `_get_filename_from_record(self, record, field_name)`: the download
    /// name taken from the record. The ``record`` argument travels as the
    /// [`record_arg`] `(model, ids)` pair.
    async fn _get_filename_from_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        let record = record_from_value(recs, &record_value)?;
        Ok(Ret::Value(get_filename_from_record(&record, &field_name).await?))
    }
}

odoo_orm::method! {
    /// `_get_stream_from(self, record, field_name='raw', filename=None,
    /// filename_field='name', mimetype=None,
    /// default_mimetype='application/octet-stream')`: create a
    /// `odoo.http.Stream` from a record's binary field.
    ///
    /// :param record: the record where to load the data from.
    /// :param field_name: the binary field where to load the data from.
    /// :param filename: when the stream is downloaded by a browser,
    ///     what filename it should have on disk. By default it is
    ///     ``{model}-{id}-{field}.{extension}``, the extension is
    ///     determined thanks to the mimetype.
    /// :param filename_field: like ``filename`` but use one of the
    ///     record's char field as filename.
    /// :param mimetype: the data mimetype to use instead of the stored
    ///     one (attachment) or the one determined by ``guess_mimetype``.
    /// :param default_mimetype: the mimetype to use when the mimetype
    ///     couldn't be determined. By default it is
    ///     ``application/octet-stream``.
    ///
    /// The ``record`` argument travels as the [`record_arg`] `(model, ids)`
    /// pair; the answer is the `odoo.http.Stream` as an object token.
    async fn _get_stream_from(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", "raw".to_string())?;
        let filename: Option<String> = p.opt("filename")?;
        let filename_field: String = p.get("filename_field", "name".to_string())?;
        let mimetype: Option<String> = p.opt("mimetype")?;
        let default_mimetype: String = p.get("default_mimetype", "application/octet-stream".to_string())?;
        p.done()?;
        let record = record_from_value(recs, &record_value)?;
        let stream = get_stream_from(
            recs,
            &record,
            &field_name,
            filename,
            &filename_field,
            mimetype,
            &default_mimetype,
        )
        .await?;
        Ok(Ret::Value(odoo::tokens::to_token(stream)))
    }
}

odoo_orm::method! {
    /// `_get_image_stream_from(self, record, field_name='raw', filename=None,
    /// filename_field='name', mimetype=None,
    /// default_mimetype='application/octet-stream', placeholder=None,
    /// width=0, height=0, crop=False, quality=0)`: create a
    /// `odoo.http.Stream` from a record's binary field, equivalent of
    /// `_get_stream_from` but for images.
    ///
    /// In case the record does not exist or is not accessible, the
    /// alternative ``placeholder`` path is used instead. If not set,
    /// a path is determined via
    /// :meth:`~odoo.models.BaseModel._get_placeholder_filename` which
    /// ultimately fallbacks on ``web/static/img/placeholder.png``.
    ///
    /// In case the arguments ``width``, ``height``, ``crop`` or
    /// ``quality`` are given, the image will be post-processed and the
    /// ETags (the unique cache http header) will be updated
    /// accordingly. See also :func:`odoo.tools.image.image_process`.
    ///
    /// :param record: the record where to load the data from.
    /// :param field_name: the binary field where to load the data from.
    /// :param filename: when the stream is downloaded by a browser,
    ///     what filename it should have on disk. By default it is
    ///     ``{model}-{id}-{field}.{extension}``, the extension is
    ///     determined thanks to the mimetype.
    /// :param filename_field: like ``filename`` but use one of the
    ///     record's char field as filename.
    /// :param mimetype: the data mimetype to use instead of the stored
    ///     one (attachment) or the one determined by ``guess_mimetype``.
    /// :param default_mimetype: the mimetype to use when the mimetype
    ///     couldn't be determined. By default it is
    ///     ``application/octet-stream``.
    /// :param placeholder: in case the image is not found or
    ///     unaccessible, the :func:`~odoo.tools.misc.file_path` of an
    ///     image to use instead. When not set it uses
    ///     :meth:`models.BaseModel._get_placeholder_filename`, and
    ///     fallbacks on using ``web/static/img/placeholder.png``.
    /// :param width: if not zero, the width of the resized image.
    /// :param height: if not zero, the height of the resized image.
    /// :param crop: if true, crop the image instead of rezising it.
    /// :param quality: if not zero, the quality of the resized image.
    ///
    /// The ``record`` argument travels as the [`record_arg`] `(model, ids)`
    /// pair; the answer is the `odoo.http.Stream` as an object token.
    async fn _get_image_stream_from(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", "raw".to_string())?;
        let filename: Option<String> = p.opt("filename")?;
        let filename_field: String = p.get("filename_field", "name".to_string())?;
        let mimetype: Option<String> = p.opt("mimetype")?;
        let default_mimetype: String = p.get("default_mimetype", "application/octet-stream".to_string())?;
        let placeholder: Option<String> = p.opt("placeholder")?;
        let width: i64 = p.get("width", 0)?;
        let height: i64 = p.get("height", 0)?;
        let crop: Value = p.get("crop", Value::from(false))?;
        let quality: i64 = p.get("quality", 0)?;
        p.done()?;
        let record = record_from_value(recs, &record_value)?;
        let stream = get_image_stream_from(
            recs,
            &record,
            &field_name,
            filename,
            &filename_field,
            mimetype,
            &default_mimetype,
            placeholder,
            width,
            height,
            &crop,
            quality,
        )
        .await?;
        Ok(Ret::Value(odoo::tokens::to_token(stream)))
    }
}

odoo_orm::method! {
    /// `_get_placeholder_stream(self, path='')`: a `odoo.http.Stream` over the
    /// placeholder image file; returned as an object token.
    async fn _get_placeholder_stream(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let path: String = p.get("path", String::new())?;
        p.done()?;
        Ok(Ret::Value(odoo::tokens::to_token(placeholder_stream(&path)?)))
    }
}

odoo_orm::method! {
    /// `_placeholder(self, path='')`: the placeholder image bytes, read with
    /// `tools.misc.file_open` restricted to `.png`/`.jpg` files.
    async fn _placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let path: String = p.get("path", String::new())?;
        p.done()?;
        let path = if path.is_empty() { DEFAULT_PLACEHOLDER_PATH } else { path.as_str() };
        let mut file = odoo_tools::misc::file_open(path, "rb", &[".png", ".jpg"], &[])?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut data)
            .map_err(|e| OdooError::internal(format!("could not read {path}: {e}")))?;
        Ok(Ret::Value(Value::binary(data)))
    }
}

/// The classes of this Python file, for `mixins::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrBinary)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `common_fields` condition of `_get_filename_from_record`
    /// (ir_binary.py:106): the field `name` and the fields ending with
    /// `filename`, `_name`, `_fname` or `_file` are filename fields.
    #[test]
    fn test_matches_common_filename_field() {
        assert!(matches_common_filename_field("name"));
        assert!(matches_common_filename_field("filename"));
        assert!(matches_common_filename_field("avatar_file_name"));
        assert!(matches_common_filename_field("signature__name"));
        assert!(matches_common_filename_field("logo_fname"));
        assert!(matches_common_filename_field("image_file"));
        // not a filename field
        assert!(!matches_common_filename_field("nametag"));
        assert!(!matches_common_filename_field("image_1920"));
        assert!(!matches_common_filename_field(""));
    }

    /// The default placeholder path constant (ir_binary.py:16).
    #[test]
    fn test_default_placeholder_path() {
        assert_eq!(DEFAULT_PLACEHOLDER_PATH, "web/static/img/placeholder.png");
    }

    /// The `(model, ids)` record-argument convention: the pair built by
    /// [`record_arg`] is re-browsed by [`record_from_value`] on the same
    /// environment, keeping the model, the ids and the context.
    #[test]
    fn test_record_arg_round_trip() {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::{ModelClass, ModelMeta};
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("test_ir_binary_record_arg", Vec::new());
        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner
            .fields
            .insert("image".into(), odoo_orm::fields::FieldDef::binary("image"));
        registry.set_model("res.partner", Arc::new(partner));
        registry.set_model("ir.binary", Arc::new(ModelClass::new("ir.binary", ModelMeta::new("ir.binary"))));
        let env = Environment::detached(Arc::new(registry));
        let record = env
            .model("res.partner")
            .with_context(vals! {"download_attachments": true})
            .browse(vec![7, 12]);

        let value = record_arg(&record).unwrap();
        assert_eq!(value, v!(["res.partner", v!([7, 12])]));

        let ir_binary = env.model("ir.binary").with_context(vals! {"download_attachments": true});
        let rebuilt = record_from_value(&ir_binary, &value).unwrap();
        assert_eq!(rebuilt.model_name(), "res.partner");
        assert_eq!(rebuilt.int_ids().unwrap(), vec![7, 12]);
        assert!(rebuilt.env().context().get("download_attachments").is_some_and(Value::is_truthy));

        // not a (model, ids) pair: an internal error, not a bogus recordset
        assert!(record_from_value(&ir_binary, &v!("res.partner")).is_err());
        assert!(record_from_value(&ir_binary, &v!({"a": 1})).is_err());
    }

    /// `mimetypes.guess_extension` (the `mime_guess` database): the canonical
    /// extension, `''` when unknown.
    #[test]
    fn test_guess_extension() {
        assert_eq!(guess_extension(Some("application/pdf")), ".pdf");
        assert_eq!(guess_extension(Some("image/png")), ".png");
        assert_eq!(guess_extension(Some("application/x-not-a-known-type")), "");
        assert_eq!(guess_extension(None), "");
    }

    /// The download-name post-processing of `_get_stream_from`
    /// (ir_binary.py:177-180).
    #[test]
    fn test_finalize_download_name() {
        // the existing extension is kept
        assert_eq!(finalize_download_name("report.txt", Some("application/pdf")), "report.txt");
        // no extension: guessed from the mimetype
        assert_eq!(finalize_download_name("report", Some("application/pdf")), "report.pdf");
        assert_eq!(finalize_download_name("image", Some("image/png")), "image.png");
        // no mimetype either: the name as it is
        assert_eq!(finalize_download_name("report", None), "report");
        assert_eq!(finalize_download_name("archive", Some("application/x-unknown")), "archive");
        // newlines become underscores
        assert_eq!(finalize_download_name("a\nb\rc.doc", None), "a_b_c.doc");
        // the stem is truncated to 100 characters, the extension is kept
        let long = format!("{}.txt", "x".repeat(120));
        let finalized = finalize_download_name(&long, None);
        assert_eq!(finalized.chars().count(), 104, "{finalized}");
        assert!(finalized.ends_with(".txt"));
        assert_eq!(&finalized[..100], &"x".repeat(100));
    }

    /// `is_resource_modified` (the werkzeug conditional GET the
    /// `_get_image_stream_from` runs before reprocessing an image).
    #[test]
    fn test_is_resource_modified() {
        let last_modified =
            parse_date(Some("Wed, 21 Oct 2026 07:28:00 GMT")).expect("a parsed date");
        let environ = |headers: &[(&str, &str)]| {
            let mut request = SendFileRequest {
                method: "GET".to_string(),
                if_modified_since: None,
                if_none_match: None,
                if_range: None,
                if_match: None,
                range: None,
            };
            for (name, value) in headers {
                match *name {
                    "if-modified-since" => request.if_modified_since = Some(value.to_string()),
                    "if-none-match" => request.if_none_match = Some(value.to_string()),
                    "if-match" => request.if_match = Some(value.to_string()),
                    _ => unreachable!("test header"),
                }
            }
            request
        };
        let etag = "7c9d0e";
        // no conditional headers: modified
        assert!(is_resource_modified(&environ(&[]), Some(etag), Some(last_modified)));
        // If-Modified-Since at the modification date: not modified
        assert!(!is_resource_modified(
            &environ(&[("if-modified-since", "Wed, 21 Oct 2026 07:28:00 GMT")]),
            Some(etag),
            Some(last_modified),
        ));
        // modified after the client's copy: modified
        assert!(is_resource_modified(
            &environ(&[("if-modified-since", "Tue, 20 Oct 2026 07:28:00 GMT")]),
            Some(etag),
            Some(last_modified),
        ));
        // a matching If-None-Match (quoted, weak comparison): not modified
        assert!(!is_resource_modified(
            &environ(&[("if-none-match", &format!("\"{etag}\""))]),
            Some(etag),
            Some(last_modified),
        ));
        assert!(!is_resource_modified(
            &environ(&[("if-none-match", &format!("W/\"{etag}\""))]),
            Some(etag),
            Some(last_modified),
        ));
        // a different etag: modified
        assert!(is_resource_modified(
            &environ(&[("if-none-match", "\"other\"")]),
            Some(etag),
            Some(last_modified),
        ));
        // a matching If-None-Match answers over a stale If-Modified-Since
        assert!(!is_resource_modified(
            &environ(&[
                ("if-modified-since", "Tue, 20 Oct 2026 07:28:00 GMT"),
                ("if-none-match", &format!("\"{etag}\"")),
            ]),
            Some(etag),
            Some(last_modified),
        ));
        // a failing If-Match: 412 material, reported as unmodified
        assert!(!is_resource_modified(
            &environ(&[("if-match", "\"other\"")]),
            Some(etag),
            Some(last_modified),
        ));
        // no etag on the stream: only the date decides
        assert!(is_resource_modified(
            &environ(&[("if-none-match", &format!("\"{etag}\""))]),
            None,
            Some(last_modified),
        ));
    }

    /// The `_get_placeholder_stream` body (`Stream::from_path` with the
    /// `.png`/`.jpg` filter), against a temp file under the crate dir (the
    /// fallback root path of `file_path`, like the tests of odoo-http).
    #[test]
    fn test_placeholder_stream() {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&dir).unwrap();
        dir.push(format!("test_placeholder_{}.png", std::process::id()));
        std::fs::write(&dir, b"png").unwrap();

        let stream = placeholder_stream(&dir.to_string_lossy()).unwrap();
        assert_eq!(stream.type_, StreamType::Path);
        assert_eq!(stream.mimetype.as_deref(), Some("image/png"));
        let file_name = stream
            .path
            .as_deref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str());
        assert_eq!(file_name, dir.file_name().and_then(|name| name.to_str()));

        // a path outside the allowed extensions is refused (like `file_path`)
        let other = dir.with_extension("js");
        std::fs::write(&other, b"js").unwrap();
        assert!(placeholder_stream(&other.to_string_lossy()).is_err());

        std::fs::remove_file(&dir).ok();
        std::fs::remove_file(&other).ok();
    }
}
