//! Port of `odoo/addons/base/models/ir_binary.py` (unit base-mixins).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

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
    /// Not portable yet: the return type is `odoo.http.Stream`, which lives in
    /// the odoo-http crate (not a dependency of the base crate), and the first
    /// argument is a recordset, which cannot cross `Records::call`
    /// (docs/ORM_DESIGN.md §14).
    async fn _record_to_stream(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_binary.py:65 returns odoo.http.Stream -- add odoo-http to the base crate (used by unit web-ctl-binary)")
    }
}

odoo_orm::method! {
    /// `_get_filename_from_record(self, record, field_name)`: the download
    /// name taken from the record. The first argument is a recordset, which
    /// cannot cross `Records::call` (docs/ORM_DESIGN.md §14); the condition on
    /// ``field_name`` is tested in `matches_common_filename_field`.
    async fn _get_filename_from_record(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_binary.py:105 takes a recordset argument which cannot cross Records::call (needs an ids+model call convention)")
    }
}

odoo_orm::method! {
    /// `_get_stream_from(self, record, field_name='raw', filename=None,
    /// filename_field='name', mimetype=None,
    /// default_mimetype='application/octet-stream')`: create a
    /// `odoo.http.Stream` from a record's binary field.
    ///
    /// Not portable yet: the return type is `odoo.http.Stream` (odoo-http
    /// crate) and the guess_mimetype/file streaming machinery of
    /// `odoo.http.stream` is not in this unit.
    async fn _get_stream_from(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_binary.py:116 returns odoo.http.Stream -- add odoo-http to the base crate (used by unit web-ctl-binary)")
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
    /// Not portable yet: depends on `_get_stream_from`, on
    /// `werkzeug.http.is_resource_modified` against the current request
    /// (`odoo.http.request`) and on `odoo.http.Stream`.
    async fn _get_image_stream_from(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_binary.py:184 uses odoo.http.Stream + odoo.http.request (werkzeug conditional GET) -- add odoo-http to the base crate (used by unit web-ctl-binary)")
    }
}

odoo_orm::method! {
    /// `_get_placeholder_stream(self, path='')`: a `odoo.http.Stream` over the
    /// placeholder image file.
    async fn _get_placeholder_stream(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_binary.py:289 returns Stream.from_path -- needs odoo-http (used by unit web-ctl-binary)")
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
}
