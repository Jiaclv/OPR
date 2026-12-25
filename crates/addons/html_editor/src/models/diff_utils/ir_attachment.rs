//! Port of `odoo/addons/html_editor/models/ir_attachment.py` (unit
//! html_editor-mdl-diff_utils): the media-dialog and image-src extensions of
//! `ir.attachment`.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `SUPPORTED_IMAGE_MIMETYPES` (ir_attachment.py:9): the mimetypes the image
/// src is computed for, mapped to their canonical extension.
pub const SUPPORTED_IMAGE_MIMETYPES: &[(&str, &str)] = &[
    ("image/gif", ".gif"),
    ("image/jpe", ".jpe"),
    ("image/jpeg", ".jpeg"),
    ("image/jpg", ".jpg"),
    ("image/png", ".png"),
    ("image/svg+xml", ".svg"),
    ("image/webp", ".webp"),
];

/// `ir.attachment` extension (`models.Model`, `_inherit = "ir.attachment"`).
pub struct IrAttachment;

impl ModelDef for IrAttachment {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.attachment"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // local_url = fields.Char("Attachment URL", compute='_compute_local_url')
            FieldDef::char("local_url")
                .string("Attachment URL")
                .compute("_compute_local_url"),
            // image_src = fields.Char(compute='_compute_image_src')
            FieldDef::char("image_src").compute("_compute_image_src"),
            // image_width = fields.Integer(compute='_compute_image_size')
            FieldDef::integer("image_width").compute("_compute_image_size"),
            // image_height = fields.Integer(compute='_compute_image_size')
            FieldDef::integer("image_height").compute("_compute_image_size"),
            // original_id = fields.Many2one('ir.attachment',
            //     string="Original (unoptimized, unresized) attachment",
            //     index='btree_not_null', ondelete='cascade')
            FieldDef::many2one("original_id", "ir.attachment")
                .string("Original (unoptimized, unresized) attachment")
                .index(IndexSpec::BTreeNotNull)
                .ondelete("cascade"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_local_url", _compute_local_url),
            // @api.depends('mimetype', 'url', 'name')
            Method::new("_compute_image_src", _compute_image_src)
                .depends(&["mimetype", "url", "name"]),
            // @api.depends('mimetype', 'raw')
            Method::new("_compute_image_size", _compute_image_size)
                .depends(&["mimetype", "raw"]),
            Method::new("_get_media_info", _get_media_info),
            // @api.model
            Method::new("_get_media_fields", _get_media_fields).model(),
            Method::new("_can_bypass_rights_on_media_dialog", _can_bypass_rights_on_media_dialog),
            Method::new("_get_mimetype_exempt_groups", _get_mimetype_exempt_groups),
        ]
    }
}

odoo_orm::method! {
    /// `_compute_local_url(self)` (ir_attachment.py:34): the attachment url,
    /// or the `/web/image/` route of the attachment.
    async fn _compute_local_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for attachment in recs.iter() {
            let url = attachment.get("url").await?;
            if url.is_truthy() {
                attachment.set("local_url", url).await?;
            } else {
                // attachment.local_url = '/web/image/%s?unique=%s' % (
                //     attachment.id, attachment.checksum)
                let id = attachment.id()?.to_value();
                let checksum = attachment.get("checksum").await?;
                attachment.set(
                    "local_url",
                    v!(format!("/web/image/{id}?unique={checksum}")),
                )
                .await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.depends('mimetype', 'url', 'name') _compute_image_src(self)`
    /// (ir_attachment.py:42): the `src` of the image (local route, redirect
    /// route for remote urls, or cache-busted url).
    async fn _compute_image_src(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for attachment in recs.iter() {
            // Only add a src for supported images
            let mimetype = attachment.get("mimetype").await?;
            let mimetype = mimetype.as_str().unwrap_or_default();
            let mimetype = mimetype.split(';').next().unwrap_or_default();
            if mimetype.is_empty() || !supported_image_mimetype(mimetype) {
                attachment.set("image_src", Value::Bool(false)).await?;
                continue;
            }

            let attachment_type = attachment.get("type").await?;
            if attachment_type.as_str() == Some("url") {
                let url = attachment.get("url").await?;
                let url = url.as_str().unwrap_or_default();
                // Only check if the url starts with a '/' is not enough to
                // define that it is a local url as it could also be an external
                // protocol relative url.
                if url.starts_with('/') && !url.starts_with("//") {
                    // Local URL
                    attachment.set("image_src", Value::from(url)).await?;
                } else {
                    // name = quote(attachment.name)
                    let name = attachment.get("name").await?;
                    let name = name.as_str().unwrap_or_default();
                    let id = attachment.id()?.to_value();
                    attachment
                        .set("image_src", v!(format!("/web/image/{id}-redirect/{}", quote(name))))
                        .await?;
                }
            } else {
                // Adding unique in URLs for cache-control
                let checksum = attachment.get("checksum").await?;
                // unique = attachment.checksum[:8] if attachment.checksum else '0'
                let unique = match checksum.as_str() {
                    Some(checksum) if !checksum.is_empty() => checksum[..8.min(checksum.len())].to_string(),
                    _ => "0".to_string(),
                };
                let url = attachment.get("url").await?;
                if url.is_truthy() {
                    // For attachments-by-url, unique is used as a cachebuster.
                    // They currently do not leverage max-age headers.
                    let url = url.as_str().unwrap_or_default();
                    let separator = if url.contains('?') { "&" } else { "?" };
                    attachment
                        .set("image_src", v!(format!("{url}{separator}unique={unique}")))
                        .await?;
                } else {
                    // name = quote(attachment.name)
                    let name = attachment.get("name").await?;
                    let name = name.as_str().unwrap_or_default();
                    let id = attachment.id()?.to_value();
                    attachment
                        .set("image_src", v!(format!("/web/image/{id}-{unique}/{}", quote(name))))
                        .await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.depends('mimetype', 'raw') _compute_image_size(self)`
    /// (ir_attachment.py:72): the pixel size of the raw image, `(0, 0)` when
    /// it cannot be decoded.
    ///
    /// The Python decodes with PIL (`attachment.raw.open()` +
    /// `Image.open(stream)`) and swallows `OSError` / `binascii.Error`; the
    /// port decodes through `odoo_tools::image::binary_to_image` (the `image`
    /// crate behind it) and treats a decoding failure the same way.
    async fn _compute_image_size(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for attachment in recs.iter() {
            let mut width = 0i64;
            let mut height = 0i64;
            let mimetype = attachment.get("mimetype").await?;
            let mimetype = mimetype.as_str().unwrap_or_default();
            if mimetype.starts_with("image/") {
                let raw = attachment.get("raw").await?;
                if let Some(data) = raw.as_binary() {
                    // with attachment.raw.open() as stream, Image.open(stream)
                    //     as image: width, height = image.size
                    // except (OSError, binascii.Error): pass
                    if let Ok(image) = odoo_tools::image::binary_to_image(data) {
                        width = i64::from(image.width());
                        height = i64::from(image.height());
                    }
                }
            }

            attachment.set("image_width", Value::from(width)).await?;
            attachment.set("image_height", Value::from(height)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_media_info(self)` (ir_attachment.py:85): return a dict with the
    /// values that we need on the media dialog.
    async fn _get_media_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // return self._read_format(self._get_media_fields())[0]
        let fields = media_fields();
        let data = recs._read_format(&fields, "_classic_read").await?;
        let first = data.into_iter().next().ok_or_else(|| {
            OdooError::internal("IndexError: list index out of range")
        })?;
        Ok(Ret::Value(Value::Object(first)))
    }
}

odoo_orm::method! {
    /// `@api.model _get_media_fields(self)` (ir_attachment.py:91): the fields
    /// `_get_media_info` reads.
    async fn _get_media_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from(media_fields())))
    }
}

/// The list `_get_media_fields` returns.
fn media_fields() -> Vec<&'static str> {
    vec![
        "original_id", "id", "name", "description", "mimetype",
        "checksum", "url", "type", "res_id", "res_model",
        "public", "access_token", "image_src", "image_width", "image_height",
    ]
}

odoo_orm::method! {
    /// `_can_bypass_rights_on_media_dialog(self, **attachment_data)`
    /// (ir_attachment.py:98): this method is meant to be overridden, for
    /// instance to allow to create image attachment despite the user not
    /// allowed to create attachment, eg:
    /// - Portal user uploading an image on the forum (bypass acl)
    /// - Non admin user uploading an unsplash image (bypass binary/url check)
    async fn _can_bypass_rights_on_media_dialog(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _attachment_data = p.remaining();
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// `_get_mimetype_exempt_groups(self)` (ir_attachment.py:107): the groups
    /// allowed to bypass the mimetype check (empty).
    async fn _get_mimetype_exempt_groups(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let _ = recs;
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!([])))
    }
}

/// Whether `mimetype` is one of `SUPPORTED_IMAGE_MIMETYPES`.
fn supported_image_mimetype(mimetype: &str) -> bool {
    SUPPORTED_IMAGE_MIMETYPES.iter().any(|(known, _)| *known == mimetype)
}

/// `urllib.parse.quote(name)` with the default `safe='/'`: the unreserved
/// characters stay as-is, everything else is percent-encoded (uppercase hex).
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for &byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' | b'/' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The classes of this Python file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrAttachment)]
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    /// A fixture `ir.attachment` with the base fields the computes and
    /// `_get_media_info` read, plus the extension fields, on a null cursor.
    /// Every field is seeded (the null cursor has no rows: an unseeded stored
    /// field read is the Python MissingError of a deleted record).
    async fn attachment_env(seed: Object) -> Records {
        let mut class = ModelClass::new("ir.attachment", ModelMeta::new("ir.attachment"));
        class.meta.log_access = false;
        let mut fields: Vec<FieldDef> = vec![
            FieldDef::id(),
            FieldDef::char("mimetype"),
            FieldDef::char("url"),
            FieldDef::char("name"),
            FieldDef::char("checksum"),
            FieldDef::binary("raw"),
            FieldDef::char("description"),
            FieldDef::char("access_token"),
            FieldDef::boolean("public"),
            FieldDef::integer("res_id"),
            FieldDef::char("res_model"),
            FieldDef::many2one("original_id", "ir.attachment"),
            FieldDef::selection(
                "type",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("binary".to_string(), "File Content".to_string()),
                    ("url".to_string(), "URL".to_string()),
                ]),
            ),
        ];
        fields.extend(IrAttachment.fields());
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
        for method in IrAttachment.methods() {
            match chains.iter_mut().find(|(name, _)| name == &method.name) {
                Some((_, methods)) => methods.insert(0, method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        let mut registry = Registry::init("test_db_he_attachment", Vec::new());
        registry.set_model("ir.attachment", Arc::new(class));
        let env = odoo_orm::environments::Environment::null_cursor(Arc::new(registry));
        let rec = env.model("ir.attachment").browse(Id::Db(1));
        // the defaults of the fields the methods read, under the caller's seed
        // (the computed image fields too: reading them on the null cursor
        // would run the computes, whose `attachment.image_src = ...` writes a
        // stored-record cache through the write machinery)
        let mut values = vals! {
            "mimetype": null,
            "url": null,
            "name": "",
            "checksum": null,
            "raw": null,
            "description": null,
            "access_token": null,
            "public": Value::Bool(false),
            "res_id": Value::Int(0),
            "res_model": Value::Bool(false),
            "original_id": null,
            "image_src": null,
            "image_width": Value::Int(0),
            "image_height": Value::Int(0),
            "type": "binary",
        };
        for (name, value) in &seed {
            values.insert(name.clone(), value.clone());
        }
        rec.update_cache(values, false).await.unwrap();
        rec
    }

    /// `_compute_local_url`: the url itself, or the /web/image route with the
    /// checksum (ir_attachment.py:34-39).
    #[tokio::test]
    async fn test_compute_local_url() {
        let rec = attachment_env(vals! {"url": "/web/content/x.png"}).await;
        rec.call("_compute_local_url", &[], &Object::new()).await.unwrap();
        assert_eq!(rec.get("local_url").await.unwrap().as_str(), Some("/web/content/x.png"));

        let rec = attachment_env(vals! {"checksum": "abcd1234"}).await;
        rec.call("_compute_local_url", &[], &Object::new()).await.unwrap();
        assert_eq!(
            rec.get("local_url").await.unwrap().as_str(),
            Some("/web/image/1?unique=abcd1234")
        );
    }

    /// `_compute_image_src` on a binary attachment with a checksum
    /// (ir_attachment.py:59-69).
    #[tokio::test]
    async fn test_compute_image_src_binary() {
        let rec = attachment_env(vals! {
            "mimetype": "image/png",
            "type": "binary",
            "checksum": "0123456789abcdef",
            "name": "my image.png",
        })
        .await;
        rec.call("_compute_image_src", &[], &Object::new()).await.unwrap();
        // unique = checksum[:8], name = quote(attachment.name)
        assert_eq!(
            rec.get("image_src").await.unwrap().as_str(),
            Some("/web/image/1-01234567/my%20image.png")
        );
    }

    /// `_compute_image_src` on url attachments: local urls pass through,
    /// remote ones go through the redirect route, the unique cache buster is
    /// appended with the right separator (ir_attachment.py:49-58, 62-66).
    #[tokio::test]
    async fn test_compute_image_src_url() {
        let rec = attachment_env(vals! {
            "mimetype": "image/png",
            "type": "url",
            "url": "/web/static/a.png",
        })
        .await;
        rec.call("_compute_image_src", &[], &Object::new()).await.unwrap();
        assert_eq!(rec.get("image_src").await.unwrap().as_str(), Some("/web/static/a.png"));

        let rec = attachment_env(vals! {
            "mimetype": "image/png",
            "type": "url",
            "url": "//example.com/a.png",
            "name": "a.png",
        })
        .await;
        rec.call("_compute_image_src", &[], &Object::new()).await.unwrap();
        assert_eq!(
            rec.get("image_src").await.unwrap().as_str(),
            Some("/web/image/1-redirect/a.png")
        );

        // an attachment-by-url gets the unique buster, '&' when the url
        // already has a query string
        let rec = attachment_env(vals! {
            "mimetype": "image/png",
            "type": "binary",
            "url": "/web/content/a.png",
            "checksum": "fedcba98",
        })
        .await;
        rec.call("_compute_image_src", &[], &Object::new()).await.unwrap();
        assert_eq!(
            rec.get("image_src").await.unwrap().as_str(),
            Some("/web/content/a.png?unique=fedcba98")
        );
        let rec = attachment_env(vals! {
            "mimetype": "image/png",
            "type": "binary",
            "url": "/web/content/a.png?download=1",
            "checksum": "fedcba98",
        })
        .await;
        rec.call("_compute_image_src", &[], &Object::new()).await.unwrap();
        assert_eq!(
            rec.get("image_src").await.unwrap().as_str(),
            Some("/web/content/a.png?download=1&unique=fedcba98")
        );
    }

    /// Unsupported mimetypes (and the `;charset` suffix) get no src
    /// (ir_attachment.py:44-47).
    #[tokio::test]
    async fn test_compute_image_src_unsupported() {
        for mimetype in ["text/plain", "", "application/pdf"] {
            let rec = attachment_env(vals! {"mimetype": mimetype, "type": "binary"}).await;
            rec.call("_compute_image_src", &[], &Object::new()).await.unwrap();
            assert_eq!(rec.get("image_src").await.unwrap(), Value::Bool(false), "{mimetype}");
        }
        // the part before the ';' is the mimetype
        let rec = attachment_env(vals! {
            "mimetype": "image/png;charset=ascii",
            "type": "binary",
            "checksum": "0123456789abcdef",
            "name": "a.png",
        })
        .await;
        rec.call("_compute_image_src", &[], &Object::new()).await.unwrap();
        assert_eq!(
            rec.get("image_src").await.unwrap().as_str(),
            Some("/web/image/1-01234567/a.png")
        );
    }

    /// `_compute_image_size` decodes the raw bytes (ir_attachment.py:72-83);
    /// the fixture raw is a real PNG of 2x3 pixels, and a bad payload keeps
    /// `(0, 0)` like the Python `except` branch.
    #[tokio::test]
    async fn test_compute_image_size() {
        // a 2x3 RGBA png (deterministic bytes, IHDR says 2x3)
        let png: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x08, 0x06, 0x00, 0x00,
            0x00, 0xb9, 0xea, 0xde, 0x81, 0x00, 0x00, 0x00, 0x17, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9c, 0x63, 0x60, 0x10, 0x91, 0xfb, 0x0f, 0xc6, 0x5c, 0x40, 0x82, 0x0b, 0xcc, 0x01,
            0x12, 0x20, 0x0c, 0x00, 0x59, 0xa3, 0x07, 0x63, 0xc3, 0xd1, 0x32, 0x1f, 0x00, 0x00,
            0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let rec = attachment_env(vals! {"mimetype": "image/png", "raw": Value::binary(png)}).await;
        rec.call("_compute_image_size", &[], &Object::new()).await.unwrap();
        assert_eq!(rec.get("image_width").await.unwrap().as_i64(), Some(2));
        assert_eq!(rec.get("image_height").await.unwrap().as_i64(), Some(3));

        // not an image mimetype: untouched (0, 0)
        let rec = attachment_env(vals! {"mimetype": "text/plain", "raw": Value::binary(b"x")}).await;
        rec.call("_compute_image_size", &[], &Object::new()).await.unwrap();
        assert_eq!(rec.get("image_width").await.unwrap().as_i64(), Some(0));

        // an image mimetype with an undecodable payload: (0, 0), no error
        let rec = attachment_env(vals! {"mimetype": "image/png", "raw": Value::binary(b"junk")}).await;
        rec.call("_compute_image_size", &[], &Object::new()).await.unwrap();
        assert_eq!(rec.get("image_width").await.unwrap().as_i64(), Some(0));
        assert_eq!(rec.get("image_height").await.unwrap().as_i64(), Some(0));
    }

    /// `_get_media_info` is `_read_format(_get_media_fields())[0]`. The `id`
    /// read of `_read_format` needs the id in the field cache (the null cursor
    /// has no rows to fetch it from), so the test seeds it directly.
    #[tokio::test]
    async fn test_get_media_info() {
        let rec = attachment_env(vals! {"name": "a.png", "mimetype": "image/png"}).await;
        let id_field = rec.class().fields.get("id").expect("the id field").clone();
        rec.env()
            .cache()
            .set(&rec, &id_field, Value::Int(1), false)
            .await
            .unwrap();
        let ret = rec.call("_get_media_info", &[], &Object::new()).await.unwrap();
        let Ret::Value(info) = ret else { panic!("expected a value") };
        let info = info.as_object().unwrap();
        assert_eq!(info.get("name").and_then(Value::as_str), Some("a.png"));
        assert_eq!(info.get("id").and_then(Value::as_i64), Some(1));
        for field in media_fields() {
            assert!(info.contains_key(field), "missing media field {field}");
        }
    }

    /// `_get_media_fields` is the fixed list of the Python source.
    #[tokio::test]
    async fn test_get_media_fields() {
        let rec = attachment_env(Object::new()).await;
        let ret = rec.call("_get_media_fields", &[], &Object::new()).await.unwrap();
        let Ret::Value(fields) = ret else { panic!("expected a value") };
        let names: Vec<&str> = fields
            .as_slice()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(names, media_fields());
    }

    /// `_can_bypass_rights_on_media_dialog` defaults to False and swallows
    /// any attachment data (ir_attachment.py:98-105).
    #[tokio::test]
    async fn test_can_bypass_rights_on_media_dialog() {
        let rec = attachment_env(Object::new()).await;
        let ret = rec
            .call(
                "_can_bypass_rights_on_media_dialog",
                &[],
                &vals! {"name": "x.png", "data": "abc"},
            )
            .await
            .unwrap();
        assert_eq!(ret_value_of(ret), Value::Bool(false));
    }

    /// `_get_mimetype_exempt_groups` returns an empty list.
    #[tokio::test]
    async fn test_get_mimetype_exempt_groups() {
        let rec = attachment_env(Object::new()).await;
        let ret = rec.call("_get_mimetype_exempt_groups", &[], &Object::new()).await.unwrap();
        assert_eq!(ret_value_of(ret), v!([]));
    }

    /// `quote` matches `urllib.parse.quote(name)` (default `safe='/'`).
    #[test]
    fn test_quote() {
        assert_eq!(quote("my image.png"), "my%20image.png");
        assert_eq!(quote("a+b/c~d.e-f_g"), "a%2Bb/c~d.e-f_g");
        assert_eq!(quote("héllo"), "h%C3%A9llo");
        assert_eq!(quote(""), "");
    }

    /// `SUPPORTED_IMAGE_MIMETYPES` keeps the Python table.
    #[test]
    fn test_supported_image_mimetypes() {
        assert!(supported_image_mimetype("image/png"));
        assert!(supported_image_mimetype("image/svg+xml"));
        assert!(!supported_image_mimetype("image/tiff"));
        assert!(!supported_image_mimetype(""));
    }

    /// The `Value` of a `Ret`, for the tests.
    fn ret_value_of(ret: Ret) -> Value {
        match ret {
            Ret::Value(value) => value,
            Ret::None => null,
            Ret::Records(records) => Value::from(records.int_ids().unwrap()),
        }
    }
}
