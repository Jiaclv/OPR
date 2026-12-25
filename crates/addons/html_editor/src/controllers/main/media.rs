//! The module-level attachment helpers of `controllers/main.py` (unit
//! html_editor-ctl-main): `SUPPORTED_IMAGE_MIMETYPES`,
//! `get_existing_attachment` and `attachment_create`.
//!
//! The model calls go through `recs.call(...)` / `recs.model(...)` — the
//! `ir.attachment` model belongs to the `base` addon and its html_editor
//! extension to the models unit (html_editor-mdl-diff_utils).

use odoo::prelude::*;
use odoo_orm::prelude::*;

use super::http_client;

/// `SUPPORTED_IMAGE_MIMETYPES` (models/ir_attachment.py:9): the mimetypes the
/// media dialog supports, mapped to their canonical extension.
///
/// The constant lives in the models unit; the integrator replaces this copy
/// with `use crate::models::diff_utils::ir_attachment::SUPPORTED_IMAGE_MIMETYPES;`
/// (same data — see the status file).
pub const SUPPORTED_IMAGE_MIMETYPES: &[(&str, &str)] = &[
    ("image/gif", ".gif"),
    ("image/jpe", ".jpe"),
    ("image/jpeg", ".jpeg"),
    ("image/jpg", ".jpg"),
    ("image/png", ".png"),
    ("image/svg+xml", ".svg"),
    ("image/webp", ".webp"),
];

/// `mimetype in SUPPORTED_IMAGE_MIMETYPES`.
pub fn is_supported_image_mimetype(mimetype: &str) -> bool {
    SUPPORTED_IMAGE_MIMETYPES.iter().any(|(supported, _)| *supported == mimetype)
}

/// `SUPPORTED_IMAGE_MIMETYPES[mimetype]`: the canonical extension.
pub fn supported_image_extension(mimetype: &str) -> Option<&'static str> {
    SUPPORTED_IMAGE_MIMETYPES.iter().find(|(supported, _)| *supported == mimetype).map(|(_, ext)| *ext)
}

/// `_("Uploaded image's format is not supported. Try with: %s") % ', '.join(
/// SUPPORTED_IMAGE_MIMETYPES.values())` (main.py:373, main.py:406).
pub fn uploaded_image_format_error() -> String {
    let values: Vec<&str> = SUPPORTED_IMAGE_MIMETYPES.iter().map(|(_, ext)| *ext).collect();
    format!("Uploaded image's format is not supported. Try with: {}", values.join(", "))
}

/// What a dynamic call returned as a [`Value`] (`Ret::None` is the Python
/// `None`).
pub fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Null),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} returned a recordset, expected a value"))),
    }
}

/// What a dynamic call returned as an [`Object`] (a dict).
pub fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(Value::Object(object)) => Ok(object),
        Ret::Value(other) => Err(OdooError::internal(format!(
            "{what} did not return a dict, got {}",
            other.type_name()
        ))),
        Ret::None => Err(OdooError::internal(format!("{what} returned None, expected a dict"))),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} returned a recordset, expected a dict"))),
    }
}

/// What a dynamic call returned as a [`Records`] (a recordset).
pub fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::Value(other) => Err(OdooError::internal(format!(
            "{what} did not return a recordset, got {}",
            other.type_name()
        ))),
        Ret::None => Err(OdooError::internal(format!("{what} returned None, expected a recordset"))),
    }
}

/// `get_existing_attachment(IrAttachment, vals)` (main.py:57): check if an
/// attachment already exists for the same vals. Return it if so, None
/// otherwise.
pub async fn get_existing_attachment(ir_attachment: &Records, vals: &Object) -> OdooResult<Option<Records>> {
    let mut fields = vals.clone();
    // Falsy res_id defaults to 0 on attachment creation.
    let res_id = fields.get("res_id").cloned().unwrap_or(Value::Bool(false));
    fields.insert("res_id".to_string(), if res_id.is_truthy() { res_id } else { Value::Int(0) });
    let raw = fields.shift_remove("raw").unwrap_or(Value::Bool(false));
    let mut domain: Vec<Value> =
        fields.iter().map(|(field, value)| v!([field, "=", value.clone()])).collect();
    if fields.get("type").and_then(Value::as_str) == Some("url") {
        if !fields.contains_key("url") {
            return Ok(None);
        }
        domain.push(v!(["checksum", "=", false]));
    } else {
        if !raw.is_truthy() {
            return Ok(None);
        }
        let checksum = ret_value(
            ir_attachment
                .call("_compute_checksum", &[raw.clone()], &Object::new())
                .await?,
            "ir.attachment._compute_checksum",
        )?;
        domain.push(v!(["checksum", "=", checksum]));
    }
    let found = ir_attachment.search(&Value::from_vec(domain), 0, Some(1), None).await?;
    Ok((!found.is_empty()).then_some(found))
}

/// The pure prefix of `attachment_create` (main.py:80-90): the `.bmp` name
/// strip, the name fallback from the url and the `res_id` normalization.
/// Factored out so the control flow is testable without a database; the
/// result is `(name, res_id)`.
pub fn normalize_attachment_create_args(
    name: &str,
    url: Option<&str>,
    res_id: &Value,
    res_model: &str,
) -> OdooResult<(String, Value)> {
    let mut name = name.to_string();
    if name.to_lowercase().ends_with(".bmp") {
        // Avoid mismatch between content type and mimetype, see commit msg
        name.truncate(name.len() - 4);
    }
    let name = match url.filter(|url| !url.is_empty()) {
        Some(url) if name.is_empty() => {
            // Python: `name = url.split("/").pop()` — the last (possibly
            // empty) segment
            url.split('/').next_back().unwrap_or_default().to_string()
        }
        _ => name,
    };
    let res_id = if res_model != "ir.ui.view" && res_id.is_truthy() {
        // Python: `res_id = int(res_id)` — the ValueError of a non-number is
        // the internal error of the port (see digest-ctl-portal's py_int)
        Value::Int(res_id.to_i64().ok_or_else(|| {
            OdooError::internal(format!("invalid literal for int() with base 10: {}", res_id.py_repr()))
        })?)
    } else {
        Value::Bool(false)
    };
    Ok((name, res_id))
}

/// `attachment_create(IrAttachment, name='', data=False, url=False,
/// res_id=False, res_model='ir.ui.view')` (main.py:78): create and return a
/// new attachment.
///
/// `data` is `None` (the Python `False`) or the raw bytes; `url` is `None`
/// (the Python `False`) or the url string.
pub async fn attachment_create(
    ir_attachment: &Records,
    name: &str,
    data: Option<&[u8]>,
    url: Option<&str>,
    res_id: &Value,
    res_model: &str,
) -> OdooResult<Records> {
    let (name, res_id) = normalize_attachment_create_args(name, url, res_id, res_model)?;

    let mut attachment_data = vals! {
        "name": name,
        "public": res_model == "ir.ui.view",
        "res_id": res_id,
        "res_model": res_model,
    };

    let data = data.filter(|data| !data.is_empty());
    let url = url.filter(|url| !url.is_empty());
    if let Some(data) = data {
        attachment_data.insert("raw".to_string(), Value::binary(data));
        if let Some(url) = url {
            attachment_data.insert("url".to_string(), Value::from(url));
        }
    } else if let Some(url) = url {
        attachment_data.insert("type".to_string(), v!("url"));
        attachment_data.insert("url".to_string(), Value::from(url));
        // The code issues a HEAD request to retrieve headers from the URL.
        // This approach is beneficial when the URL doesn't conclude with an
        // image extension. By verifying the MIME type, the code ensures that
        // only supported image types are incorporated into the data.
        let response = http_client::head(url, 10.0).await?;
        if response.status_code == http_client::CODES_OK {
            if let Some(mime_type) = response.header("content-type") {
                if is_supported_image_mimetype(mime_type) {
                    attachment_data.insert("mimetype".to_string(), Value::from(mime_type));
                }
            }
        }
    } else {
        return Err(OdooError::user(
            "You need to specify either data or url to create an attachment.",
        ));
    }

    // Despite the user having no right to create an attachment, he can still
    // create an image attachment through some flows
    let bypasses_rights = !ir_attachment.env().is_admin().await?
        && ret_value(
            ir_attachment
                .call("_can_bypass_rights_on_media_dialog", &[], &attachment_data)
                .await?,
            "ir.attachment._can_bypass_rights_on_media_dialog",
        )?
        .is_truthy();
    if bypasses_rights {
        let attachment = ir_attachment.sudo(true).create(vec![attachment_data.clone()]).await?;
        // When portal users upload an attachment with the wysiwyg widget,
        // the access token is needed to use the image in the editor. If
        // the attachment is not public, the user won't be able to generate
        // the token, so we need to generate it using sudo
        if !attachment_data.get("public").is_some_and(Value::is_truthy) {
            attachment
                .sudo(true)
                .call("generate_access_token", &[], &Object::new())
                .await?;
        }

        if ir_attachment.env().user().get("share").await?.is_truthy() {
            // Python: `int(IrAttachment.env["ir.config_parameter"].sudo().get_int(
            //     "html_editor.max_portal_file_size", 100_000_000))`
            let max_portal_file_size = ret_value(
                ir_attachment
                    .env()
                    .model("ir.config_parameter")
                    .sudo(true)
                    .call(
                        "get_int",
                        &[v!("html_editor.max_portal_file_size")],
                        &vals! {"default": 100_000_000},
                    )
                    .await?,
                "ir.config_parameter.get_int",
            )?
            .to_i64()
            .ok_or_else(|| OdooError::internal("int() argument must be a number, not the config value"))?;
            // Python: `(attachment.mimetype or '').startswith('image/')`
            let mimetype_value = attachment.get("mimetype").await?;
            let mimetype = if mimetype_value.is_truthy() { mimetype_value.to_string() } else { String::new() };
            if !mimetype.starts_with("image/") {
                return Err(OdooError::access("Non-internal users can only upload image."));
            }
            let file_size = attachment
                .get("file_size")
                .await?
                .to_i64()
                .ok_or_else(|| OdooError::internal("ir.attachment.file_size did not return a number"))?;
            if file_size >= max_portal_file_size {
                return Err(OdooError::access("Non-internal users can't upload large files."));
            }
        }
        Ok(attachment)
    } else {
        let existing = get_existing_attachment(ir_attachment, &attachment_data).await?;
        match existing {
            Some(existing) => Ok(existing),
            None => ir_attachment.create(vec![attachment_data]).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::registry::Registry;

    /// A minimal `ir.attachment` model class on a null cursor: enough for
    /// `attachment_create` and `get_existing_attachment` (the searches find
    /// nothing, every statement succeeds).
    fn attachment_env() -> Records {
        let mut class = ModelClass::new("ir.attachment", ModelMeta::new("ir.attachment"));
        class.meta.log_access = false;
        let fields = vec![
            FieldDef::id(),
            FieldDef::char("name"),
            FieldDef::char("mimetype"),
            FieldDef::char("checksum"),
            FieldDef::char("url"),
            FieldDef::binary("raw"),
            FieldDef::char("res_model"),
            FieldDef::integer("res_id"),
            FieldDef::integer("file_size"),
            FieldDef::boolean("public"),
            FieldDef::selection(
                "type",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("binary".to_string(), "File Content".to_string()),
                    ("url".to_string(), "URL".to_string()),
                ]),
            ),
        ];
        for mut field in fields {
            let field_name = field.name.clone();
            field.setup_attrs("ir.attachment", &field_name);
            class.fields.insert(field.name.clone(), field);
        }
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            match chains.iter_mut().find(|(name, _)| name == &method.name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        chains.push(("_compute_checksum".to_string(), vec![Method::new("_compute_checksum", checksum_stub)]));
        chains.push((
            "_can_bypass_rights_on_media_dialog".to_string(),
            vec![Method::new("_can_bypass_rights_on_media_dialog", no_bypass_stub)],
        ));
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        let mut registry = Registry::init("test_db_he_ctl_media", Vec::new());
        registry.set_model("ir.attachment", Arc::new(class));
        Environment::null_cursor(Arc::new(registry)).model("ir.attachment")
    }

    odoo_orm::method! {
        /// The `_compute_checksum` of the fixture: a fixed digest (the
        /// control flow never looks at its value).
        async fn checksum_stub(
            _recs: &Records,
            _args: &[Value],
            _kwargs: &Object,
            _cx: &mut MethodCtx,
        ) -> OdooResult<Ret> {
            Ok(Ret::Value(v!("stub-checksum")))
        }
    }

    odoo_orm::method! {
        /// The base `_can_bypass_rights_on_media_dialog`: `False` like the
        /// base model.
        async fn no_bypass_stub(
            _recs: &Records,
            _args: &[Value],
            _kwargs: &Object,
            _cx: &mut MethodCtx,
        ) -> OdooResult<Ret> {
            Ok(Ret::Value(Value::Bool(false)))
        }
    }

    /// `attachment_create` without data and url raises the UserError
    /// (main.py:118).
    #[tokio::test]
    async fn test_attachment_create_requires_data_or_url() {
        let ir_attachment = attachment_env();
        let error = attachment_create(&ir_attachment, "x.png", None, None, &Value::Bool(false), "ir.ui.view")
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "You need to specify either data or url to create an attachment."
        );
    }

    /// The `.bmp` strip and the name fallback of the url (main.py:80-85).
    #[test]
    fn test_normalize_attachment_create_args_name() {
        let (name, _) =
            normalize_attachment_create_args("photo.BMP", None, &Value::Bool(false), "ir.ui.view")
                .unwrap();
        assert_eq!(name, "photo");

        let (name, _) =
            normalize_attachment_create_args("", Some("/a/b/c.png"), &Value::Bool(false), "ir.ui.view")
                .unwrap();
        assert_eq!(name, "c.png");

        // `url.split("/").pop()` — the last (possibly empty) segment
        let (name, _) =
            normalize_attachment_create_args("", Some("/a/b/"), &Value::Bool(false), "ir.ui.view")
                .unwrap();
        assert_eq!(name, "");
    }

    /// `res_id` is kept only for non-`ir.ui.view` target models, as an int
    /// (main.py:87-90); a non-number is the Python `int()` ValueError.
    #[test]
    fn test_normalize_res_id() {
        let (name, res_id) = normalize_attachment_create_args("n", None, &v!(7), "mail.thread").unwrap();
        assert_eq!(name, "n");
        assert_eq!(res_id, v!(7));

        let (_, res_id) = normalize_attachment_create_args("n", None, &v!("12"), "mail.thread").unwrap();
        assert_eq!(res_id, v!(12));

        // `res_model == 'ir.ui.view'`: the id is dropped
        let (_, res_id) = normalize_attachment_create_args("n", None, &v!(7), "ir.ui.view").unwrap();
        assert_eq!(res_id, Value::Bool(false));

        // a non-number: the Python `int("x")` ValueError
        let error = normalize_attachment_create_args("n", None, &v!("x"), "mail.thread").unwrap_err();
        assert!(error.to_string().contains("invalid literal for int() with base 10: 'x'"), "{error}");
    }

    /// `get_existing_attachment` without a url on a url-type attachment and
    /// without raw on a binary one returns None before searching
    /// (main.py:66-73).
    #[tokio::test]
    async fn test_get_existing_attachment_short_circuits() {
        let ir_attachment = attachment_env();

        // type url without url key
        let vals = vals! {"type": "url", "res_id": Value::Int(0), "res_model": "ir.ui.view"};
        assert!(get_existing_attachment(&ir_attachment, &vals).await.unwrap().is_none());

        // binary without raw
        let vals = vals! {"type": "binary", "res_id": Value::Int(0), "res_model": "ir.ui.view"};
        assert!(get_existing_attachment(&ir_attachment, &vals).await.unwrap().is_none());
    }

    /// `get_existing_attachment` builds the search domain from the vals and
    /// returns None when nothing matches (the null cursor has no rows)
    /// (main.py:64-75).
    #[tokio::test]
    async fn test_get_existing_attachment_searches() {
        let ir_attachment = attachment_env();
        // a falsy res_id defaults to 0
        let vals = vals! {
            "name": "a.png",
            "res_id": Value::Bool(false),
            "res_model": "ir.ui.view",
            "public": Value::Bool(true),
            "type": "binary",
            "raw": Value::binary(b"xx"),
        };
        assert!(get_existing_attachment(&ir_attachment, &vals).await.unwrap().is_none());

        // an url-type attachment with a url: the checksum leaf is False
        let vals = vals! {
            "name": "a.png",
            "res_id": Value::Int(0),
            "res_model": "ir.ui.view",
            "public": Value::Bool(true),
            "type": "url",
            "url": "/web/image/a.png",
        };
        assert!(get_existing_attachment(&ir_attachment, &vals).await.unwrap().is_none());
    }

    /// The mimetypes table and the format error message
    /// (ir_attachment.py:9, main.py:373).
    #[test]
    fn test_supported_image_mimetypes() {
        assert!(is_supported_image_mimetype("image/png"));
        assert!(!is_supported_image_mimetype("image/tiff"));
        assert_eq!(supported_image_extension("image/jpeg"), Some(".jpeg"));
        assert_eq!(supported_image_extension("image/tiff"), None);
        assert_eq!(
            uploaded_image_format_error(),
            "Uploaded image's format is not supported. Try with: .gif, .jpe, .jpeg, .jpg, .png, .svg, .webp"
        );
    }
}
