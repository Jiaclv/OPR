//! Port of `odoo/addons/web/models/ir_qweb_fields.py` (unit web-extensions).
//!
//! The `record` parameter of the widget methods (`record_to_html(record,
//! field_name, options)`, `_get_src_urls(record, ...)`) cannot be a `Records`
//! in the calling convention (contract §14: a `Value` cannot carry a
//! recordset), so the ir.qweb engine passes the record as its
//! `[model_name, id]` reference and these methods browse it — see
//! [`record_arg`], the status file (Deviations) and "For the integrator".

use std::sync::Arc;
use std::sync::OnceLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;
use sha2::{Digest, Sha512};

/// `ir.qweb.field.image` extension (`models.AbstractModel`,
/// `_inherit = 'ir.qweb.field.image'`).
///
/// Widget options:
///
/// ``class``
///     set as attribute on the generated <img> tag
pub struct IrQwebFieldImage;

impl ModelDef for IrQwebFieldImage {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field.image"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_src_urls", _get_src_urls),
            Method::new("_get_srcset", _get_srcset),
            Method::new("record_to_html", record_to_html).model(),
        ]
    }
}

/// `ir.qweb.field.image_url` extension (`models.AbstractModel`,
/// `_inherit = 'ir.qweb.field.image_url'`, Python `IrQwebFieldImage_Url`).
pub struct IrQwebFieldImageUrl;

impl ModelDef for IrQwebFieldImageUrl {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field.image_url"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_src_urls", _get_src_urls_image_url)]
    }
}

/// The `record` argument of the widget methods: the ir.qweb engine passes a
/// `[model_name, id]` pair (a recordset cannot travel through `call`,
/// contract §14); the method browses it in the current environment.
async fn record_arg(recs: &Records, value: &Value) -> OdooResult<Records> {
    let pair = value
        .as_slice()
        .ok_or_else(|| OdooError::internal(format!(
            "the record reference of an ir.qweb field widget must be a [model_name, id] pair, got {}",
            value.py_repr(),
        )))?;
    let model_name = pair
        .first()
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("the record reference has no model name"))?;
    let id = pair
        .get(1)
        .ok_or_else(|| OdooError::internal("the record reference has no id"))?;
    let id = Id::from_value(id)?;
    Ok(recs.env().model(model_name).browse(vec![id]))
}

/// `hashlib.sha512(str(value).encode('utf-8')).hexdigest()[:7]`: the
/// `?unique=` cache buster of the image urls.
fn unique_hash(value: &str) -> String {
    let digest = Sha512::digest(value.as_bytes());
    let hex = digest.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    hex[..7].to_string()
}

/// The `max_size` of `_get_src_urls` (ir_qweb_fields.py:29-35): the
/// `resize` option, else `"<max_width>x<max_height>"` when one of them is
/// set, else `None`.
fn image_max_size(options: &Object) -> Value {
    if options.get("resize").is_some_and(Value::is_truthy) {
        return options.get("resize").cloned().unwrap_or(null);
    }
    // max_width, max_height = options.get('max_width', 0), options.get('max_height', 0)
    let max_width = options.get("max_width").cloned().unwrap_or(v!(0));
    let max_height = options.get("max_height").cloned().unwrap_or(v!(0));
    if max_width.is_truthy() || max_height.is_truthy() {
        v!(format!("{max_width}x{max_height}"))
    } else {
        null
    }
}

/// `(filename or 'name').replace('/', '-').replace('\\', '-').replace('..', '--')`
/// (ir_qweb_fields.py:46).
fn image_filename(filename: &Value) -> String {
    let filename = if filename.is_truthy() {
        filename.to_string()
    } else {
        "name".to_string()
    };
    filename.replace('/', "-").replace('\\', "-").replace("..", "--")
}

/// `werkzeug.urls.url_quote(string, safe='/')`: percent-encode everything but
/// the ASCII letters, digits, ``_.-~`` and the safe characters (the port has
/// no werkzeug; this is `urllib.parse.quote` with the werkzeug defaults).
fn url_quote(string: &str) -> String {
    let mut out = String::with_capacity(string.len());
    for byte in string.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' | b'/' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The size list of `_get_srcset` (ir_qweb_fields.py:60).
const SIZE_LIST: [&str; 5] = ["128", "256", "512", "1024", "1920"];

/// The guard and size selection of `_get_srcset` (ir_qweb_fields.py:62-75):
/// `None` when `field_name` is not a sized image field, else
/// `(tmp_field_name, max_size)` — the field name without its size suffix, and
/// the maximum size of the image.
fn srcset_plan(field_name: &str, preview_image: Option<&str>) -> Option<(String, String)> {
    // if not field_name.endswith(size_list): return None
    if !SIZE_LIST.iter().any(|size| field_name.ends_with(size)) {
        return None;
    }
    // if not field_name.startswith('image'): return None
    if !field_name.starts_with("image") {
        return None;
    }
    // Delete the number (size) at the end of the field name
    let tmp_field_name = field_name_end_number().replace_all(field_name, "").to_string();

    // get maximum size of the image
    let selected_image = preview_image.filter(|name| !name.is_empty()).unwrap_or(field_name);
    let mut max_size = selected_image.split('_').next_back().unwrap_or_default().to_string();
    if !max_size.chars().all(|c| c.is_ascii_digit()) {
        max_size = field_name.split('_').next_back().unwrap_or_default().to_string();
    }
    Some((tmp_field_name, max_size))
}

/// The `re.sub(r'_\d+$', '', field_name)` of `_get_srcset`.
fn field_name_end_number() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"_\d+$").expect(r"_\d+$ is a valid regex"))
}

odoo_orm::method! {
    /// `_get_src_urls(self, record, field_name, options)` (ir_qweb_fields.py:23):
    /// considering the rendering options, returns the src and data-zoom-image
    /// urls.
    ///
    /// :return: src, src_zoom urls
    async fn _get_src_urls(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let record = record_arg(recs, &record_value).await?;
        let field_name: String = p.get("field_name", String::new())?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;

        let max_size = image_max_size(&options);

        // sha = hashlib.sha512(str(getattr(record, 'write_date',
        //      fields.Datetime.now())).encode('utf-8')).hexdigest()[:7]
        let write_date = record
            .get("write_date")
            .await
            .unwrap_or_else(|_| Value::from(odoo_orm::fields_temporal::datetime_now()));
        let sha = unique_hash(&write_date.to_string());
        let max_size = if max_size.is_null() {
            String::new()
        } else {
            format!("/{}", max_size)
        };

        // filename: options['filename-field'] when the record has a truthy
        // value for it, else options['filename'], else record.display_name
        let filename_field = options.get("filename-field").filter(|v| v.is_truthy()).and_then(Value::as_str);
        let filename = match filename_field {
            Some(field) if record.class().field(field).is_some() && record.get(field).await?.is_truthy() => {
                record.get(field).await?
            }
            _ => match options.get("filename").filter(|v| v.is_truthy()) {
                Some(filename) => filename.clone(),
                None => record.get("display_name").await?,
            },
        };
        let filename = image_filename(&filename);

        let preview_image = options
            .get("preview_image")
            .and_then(Value::as_str)
            .unwrap_or(&field_name);
        let src = format!(
            "/web/image/{}/{}/{}/{}/{}?unique={}",
            record.model_name(),
            record.id()?.to_value(),
            preview_image,
            max_size,
            url_quote(&filename),
            sha,
        );

        let mut src_zoom: Option<Value> = None;
        if let Some(zoom) = options.get("zoom").filter(|v| v.is_truthy()).and_then(Value::as_str) {
            // if options.get('zoom') and getattr(record, options['zoom'], None)
            if record.class().field(zoom).is_some() && record.get(zoom).await?.is_truthy() {
                src_zoom = Some(v!(format!(
                    "/web/image/{}/{}/{}/{}/{}?unique={}",
                    record.model_name(),
                    record.id()?.to_value(),
                    zoom,
                    max_size,
                    url_quote(&filename),
                    sha,
                )));
            } else {
                // elif options.get('zoom'): src_zoom = options['zoom']
                src_zoom = Some(options.get("zoom").cloned().unwrap_or(null));
            }
        }

        Ok(Ret::Value(Value::from((src, src_zoom.unwrap_or(null)))))
    }
}

odoo_orm::method! {
    /// `_get_srcset(self, record, field_name, options)` (ir_qweb_fields.py:58):
    /// the srcset of the sized image fields (`image_128`...`image_1920`), as
    /// `"src 128w, src 256w, ..."`, or `None` when the field is not a sized
    /// image field.
    async fn _get_srcset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let record = record_arg(recs, &record_value).await?;
        let field_name: String = p.get("field_name", String::new())?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;

        let preview_image = options.get("preview_image").filter(|v| v.is_truthy()).and_then(Value::as_str);
        let Some((tmp_field_name, max_size)) = srcset_plan(&field_name, preview_image) else {
            return Ok(Ret::Value(null));
        };
        let max_size = max_size.parse::<i64>().unwrap_or_default();

        let mut srcset: Vec<String> = Vec::new();
        for size in SIZE_LIST {
            if size.parse::<i64>().unwrap_or(0) > max_size {
                break;
            }
            let tmp_preview_image = format!("{tmp_field_name}_{size}");
            // if tmp_preview_image not in record._fields: continue
            if record.class().field(&tmp_preview_image).is_none() {
                continue;
            }
            // preview_options = dict(options, preview_image=tmp_preview_image)
            let mut preview_options = options.clone();
            preview_options.insert("preview_image".to_string(), Value::from(tmp_preview_image.as_str()));
            let src = if options.get("qweb_img_raw_data").map_or(false, Value::is_truthy) {
                let value = record.get(&tmp_preview_image).await?;
                if !value.is_truthy() {
                    continue;
                }
                // src = self._get_src_data_b64(value, preview_options)
                match recs
                    .call("_get_src_data_b64", &[value, Value::Object(preview_options)], &Object::new())
                    .await?
                {
                    Ret::Value(src) => src.to_string(),
                    _ => return Err(OdooError::internal("_get_src_data_b64 did not return a value")),
                }
            } else {
                // src = self._get_src_urls(record, field_name, preview_options)[0]
                match recs
                    .call(
                        "_get_src_urls",
                        &[record_arg_value(&record)?, Value::from(&field_name), Value::Object(preview_options.clone())],
                        &Object::new(),
                    )
                    .await?
                {
                    Ret::Value(urls) => urls.idx(0).cloned().unwrap_or(null).to_string(),
                    _ => return Err(OdooError::internal("_get_src_urls did not return a value")),
                }
            };
            srcset.push(format!("{src} {size}w"));
        }

        Ok(Ret::Value(Value::from(srcset.join(", "))))
    }
}

/// The `[model_name, id]` reference of a record (see [`record_arg`]), to pass
/// the record through a `call`.
fn record_arg_value(record: &Records) -> OdooResult<Value> {
    Ok(v!([record.model_name(), record.id()?.to_value()]))
}

odoo_orm::method! {
    /// `record_to_html(self, record, field_name, options)` (ir_qweb_fields.py:100).
    async fn record_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let record = record_arg(recs, &record_value).await?;
        let field_name: String = p.get("field_name", String::new())?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;

        // assert options['tagName'] != 'img', "Oddly enough, ..."
        if options.get("tagName").and_then(Value::as_str) == Some("img") {
            return Err(OdooError::internal(
                "Oddly enough, the root tag of an image field can not be img. \
                 That is because the image goes into the tag, or it gets the hose again.",
            ));
        }

        let src: Value;
        let mut src_zoom: Option<Value> = None;
        if options.get("qweb_img_raw_data").map_or(false, Value::is_truthy) {
            let value = record.get(&field_name).await?;
            if !value.is_truthy() {
                return Ok(Ret::Value(v!(false)));
            }
            // src = self._get_src_data_b64(value, options)
            src = match recs.call("_get_src_data_b64", &[value, Value::Object(options.clone())], &Object::new()).await? {
                Ret::Value(src) => src,
                _ => return Err(OdooError::internal("_get_src_data_b64 did not return a value")),
            };
        } else {
            // src, src_zoom = self._get_src_urls(record, field_name, options)
            let urls = recs
                .call(
                    "_get_src_urls",
                    &[record_arg_value(&record)?, Value::from(&field_name), Value::Object(options.clone())],
                    &Object::new(),
                )
                .await?;
            let Ret::Value(urls) = urls else {
                return Err(OdooError::internal("_get_src_urls did not return a value"));
            };
            src = urls.idx(0).cloned().unwrap_or(null);
            src_zoom = Some(urls.idx(1).cloned().unwrap_or(null));
        }

        // aclasses = ['img', 'img-fluid'] if options.get('qweb_img_responsive', True) else ['img']
        let mut aclasses: Vec<String> = if options.get("qweb_img_responsive").map_or(true, Value::is_truthy) {
            vec!["img".to_string(), "img-fluid".to_string()]
        } else {
            vec!["img".to_string()]
        };
        // aclasses += options.get('class', '').split()
        let class = options.get("class").and_then(Value::as_str).unwrap_or("");
        aclasses.extend(class.split_whitespace().map(str::to_string));
        let classes = aclasses
            .iter()
            .map(|class| odoo_tools::misc::html_escape(&Value::from(class.as_str())))
            .collect::<Vec<_>>()
            .join(" ");

        // alt: options['alt-field'] when the record has a truthy value for it,
        // else options['alt'] (when set), else record.display_name
        let alt_field = options.get("alt-field").filter(|v| v.is_truthy()).and_then(Value::as_str);
        let alt = match alt_field {
            Some(field) if record.class().field(field).is_some() && record.get(field).await?.is_truthy() => {
                odoo_tools::misc::html_escape(&record.get(field).await?)
            }
            _ => match options.get("alt").filter(|v| !v.is_null()) {
                Some(alt) => alt.to_string(),
                None => odoo_tools::misc::html_escape(&record.get("display_name").await?),
            },
        };

        let srcset = match recs
            .call(
                "_get_srcset",
                &[record_arg_value(&record)?, Value::from(&field_name), Value::Object(options.clone())],
                &Object::new(),
            )
            .await?
        {
            Ret::Value(srcset) => srcset,
            _ => return Err(OdooError::internal("_get_srcset did not return a value")),
        };

        let mut atts = Object::new();
        atts.insert("src".to_string(), src);
        if srcset.is_truthy() {
            atts.insert("srcset".to_string(), srcset);
        }
        atts.insert("itemprop".to_string(), options.get("itemprop").filter(|v| v.is_truthy()).cloned().unwrap_or(null));
        atts.insert("class".to_string(), v!(classes));
        atts.insert("style".to_string(), options.get("style").cloned().unwrap_or(null));
        atts.insert("width".to_string(), options.get("width").cloned().unwrap_or(null));
        atts.insert("height".to_string(), options.get("height").cloned().unwrap_or(null));
        atts.insert("alt".to_string(), v!(alt));
        atts.insert("data-zoom".to_string(), src_zoom.clone().filter(Value::is_truthy).map(|_| v!("1")).unwrap_or(null));
        atts.insert("data-zoom-image".to_string(), src_zoom.unwrap_or(null));
        atts.insert(
            "data-no-post-process".to_string(),
            options.get("data-no-post-process").cloned().unwrap_or(null),
        );

        // atts = self.env['ir.qweb']._post_processing_att('img', atts)
        let atts = match recs
            .model("ir.qweb")
            .call("_post_processing_att", &[v!("img"), Value::Object(atts)], &Object::new())
            .await?
        {
            Ret::Value(atts) => atts,
            _ => return Err(OdooError::internal("_post_processing_att did not return a value")),
        };
        let atts = atts
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_post_processing_att did not return a dict"))?;

        // img = '<img attr="value" .../>' — only the attributes that are not
        // `None` (Python `if value is not None`)
        let mut img = String::from("<img");
        for (name, value) in &atts {
            if !value.is_null() {
                img.push(' ');
                img.push_str(&odoo_tools::misc::html_escape(&Value::from(name.as_str())));
                img.push_str("=\"");
                img.push_str(&odoo_tools::misc::html_escape(value));
                img.push('"');
            }
        }
        img.push_str("/>");

        Ok(Ret::Value(v!(img)))
    }
}

odoo_orm::method! {
    /// `_get_src_urls(self, record, field_name, options)` of
    /// `IrQwebFieldImage_Url` (ir_qweb_fields.py:164).
    async fn _get_src_urls_image_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let record = record_arg(recs, &record_value).await?;
        let field_name: String = p.get("field_name", String::new())?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;

        // image_url = record[options.get('preview_image', field_name)]
        let preview_image = options
            .get("preview_image")
            .and_then(Value::as_str)
            .unwrap_or(&field_name);
        let image_url = record.get(preview_image).await?;
        // return image_url, options.get("zoom", None)
        Ok(Ret::Value(Value::from((image_url, options.get("zoom").cloned().unwrap_or(null)))))
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrQwebFieldImage), Arc::new(IrQwebFieldImageUrl)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_image_filename_sanitized() {
        // (filename or 'name'), then '/' '\\' and '..' are defused
        assert_eq!(image_filename(&v!("a/b\\c..d")), "a-b-c--d");
        assert_eq!(image_filename(&v!("../etc/passwd")), "---etc-passwd");
        assert_eq!(image_filename(&v!("")), "name");
        assert_eq!(image_filename(&v!(false)), "name");
    }

    #[test]
    fn test_image_max_size() {
        // resize wins
        assert_eq!(image_max_size(&vals! {"resize": v!("200x200")}), v!("200x200"));
        // else max_width/max_height formatted as WxH when set
        assert_eq!(image_max_size(&vals! {"max_width": v!(640)}), v!("640x0"));
        assert_eq!(image_max_size(&vals! {"max_width": v!(640), "max_height": v!(480)}), v!("640x480"));
        // else None
        assert!(image_max_size(&Object::new()).is_null());
        // falsy values are like missing ones
        assert!(image_max_size(&vals! {"max_width": v!(0), "max_height": v!(false)}).is_null());
    }

    #[test]
    fn test_unique_hash_is_sha512_prefix7() {
        // hashlib.sha512(b'abc').hexdigest()[:7]
        assert_eq!(unique_hash("abc"), "ddaf35a");
        // stable and short
        assert_eq!(unique_hash("x"), unique_hash("x"));
        assert_eq!(unique_hash("x").len(), 7);
    }

    #[test]
    fn test_url_quote() {
        // safe characters (letters, digits, _. - ~ and '/') stay as they are
        assert_eq!(url_quote("aZ0_.-~/x"), "aZ0_.-~/x");
        // space and specials are percent-encoded, uppercase hex
        assert_eq!(url_quote("a b"), "a%20b");
        assert_eq!(url_quote("100%"), "100%25");
        // non-ASCII is encoded as UTF-8 bytes
        assert_eq!(url_quote("ä"), "%C3%A4");
    }

    #[test]
    fn test_srcset_plan() {
        // a sized image field: the name without its size suffix, and the max size
        assert_eq!(srcset_plan("image_1024", None), Some(("image".to_string(), "1024".to_string())));
        assert_eq!(srcset_plan("image_company_512", None), Some(("image_company".to_string(), "512".to_string())));
        // preview_image gives the max size when it is a sized one
        assert_eq!(
            srcset_plan("image_company_512", Some("image_company_256")),
            Some(("image_company".to_string(), "256".to_string()))
        );
        // a non-sized preview_image falls back on the field name
        assert_eq!(
            srcset_plan("image_512", Some("image_small")),
            Some(("image".to_string(), "512".to_string()))
        );
        // not an image field, or not ending with a size: None
        assert_eq!(srcset_plan("name", None), None);
        assert_eq!(srcset_plan("logo_512", None), None);
        assert_eq!(srcset_plan("image", None), None);
        assert_eq!(srcset_plan("image_company", None), None);
    }
}
