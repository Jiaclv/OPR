//! Port of the content part of `odoo/addons/base/models/ir_attachment.py`
//! (unit base-ir-attachment): the `raw` computed field (`_compute_raw`,
//! `_inverse_raw`, `_get_datas_related_values`), the checksum, the mimetype
//! computation, `_check_contents` / `_postprocess_contents`, `_index` and
//! `get_serving_groups` (ir_attachment.py:105-111, 402-598, 601-607).

use std::sync::OnceLock;

use odoo::prelude::*;
use odoo_orm::fields_binary::{
    binary_content, binary_filename, binary_is_truthy, binary_value, empty_binary_value,
};
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

use super::{
    _logger, call_value, config_parameter_int, config_parameter_str, file_fname, sha1_hex,
    DEFAULT_BUFFER_SIZE,
};
use super::storage::{same_content, storage as storage_of};

// ---------------------------------------------------------------------------
// Pure helpers (tested without a database)
// ---------------------------------------------------------------------------

/// `_compute_checksum(bin_data)`: compute the checksum for the given bytes;
/// an empty file has a checksum too (for caching).
pub fn compute_checksum(bin_data: &[u8]) -> String {
    // hashlib.sha1(bin_data or b'').hexdigest()
    sha1_hex(bin_data)
}

/// `_compute_mimetype(values)`: compute the mimetype of the given values.
///
/// :param values: dict of values to create or write an ir_attachment
/// :return mime: string indicating the mimetype, or application/octet-stream
///     by default
pub fn compute_mimetype(values: &Object) -> OdooResult<String> {
    let mut mimetype: Option<String> = values
        .get("mimetype")
        .filter(|value| value.is_truthy())
        .and_then(Value::as_str)
        .map(str::to_string);
    if mimetype.is_none() {
        if let Some(name) = values.get("name").filter(|value| value.is_truthy()) {
            // mimetypes.guess_type(values['name'])[0]
            let name = name.as_str().unwrap_or_default();
            mimetype = odoo_tools::send_file::guess_type(name).0.map(str::to_string);
        }
    }
    if mimetype.is_none() {
        if let Some(url) = values.get("url").filter(|value| value.is_truthy()) {
            // mimetypes.guess_type(values['url'].split('?')[0])[0]
            let base = url.as_str().unwrap_or_default().split('?').next().unwrap_or_default();
            mimetype = odoo_tools::send_file::guess_type(base).0.map(str::to_string);
        }
    }
    if mimetype.as_deref().is_none_or(|m| m == "application/octet-stream") {
        if let Some(raw) = values.get("raw").filter(|value| value.is_truthy()) {
            // `isinstance(raw, BinaryValue)`: the port's binary values always
            // carry bytes; `raw.mimetype` guesses from the content, and falls
            // through to the content itself when unknown
            let content = binary_content(raw).ok_or_else(|| {
                OdooError::internal(format!("Expecting raw bytes, got {}", raw.type_name()))
            })?;
            let guessed = odoo_tools::mimetypes::guess_mimetype(content, "");
            if !guessed.is_empty() {
                return Ok(guessed);
            }
        }
    }
    Ok(mimetype
        .map(|m| m.to_lowercase())
        .unwrap_or_else(|| "application/octet-stream".to_string()))
}

/// The `[\x20-\x7E]{4,}` word regex of `_index`.
fn word_re() -> &'static regex::bytes::Regex {
    static WORD_RE: OnceLock<regex::bytes::Regex> = OnceLock::new();
    WORD_RE.get_or_init(|| regex::bytes::Regex::new(r"[\x20-\x7E]{4,}").expect("valid regex"))
}

/// `file.readline(io.DEFAULT_BUFFER_SIZE)` over an in-memory buffer: at most
/// ``size`` bytes, cut after a newline when one occurs within the window.
/// The iterator yields `b''`-free lines; it stops at the end of the data
/// (Python iterates `until readline(...) == b''`).
fn readlines(data: &[u8], size: usize) -> impl Iterator<Item = &[u8]> {
    let mut pos = 0;
    std::iter::from_fn(move || {
        if pos >= data.len() {
            return None;
        }
        let end = (pos + size).min(data.len());
        let window = &data[pos..end];
        let cut = window.iter().position(|byte| *byte == b'\n').map_or(window.len(), |i| i + 1);
        let line = &window[..cut];
        pos += cut;
        Some(line)
    })
}

/// `_index(bin_data, file_type, checksum=None)`: compute the index content of
/// the given binary data. This is a Rust implementation of the unix command
/// 'strings'; the index content is computed only for text types.
pub fn index_content(bin_data: &[u8], file_type: &str) -> Option<String> {
    if !file_type.is_empty() && file_type.starts_with("text/") {
        let words: Vec<String> = readlines(bin_data, DEFAULT_BUFFER_SIZE)
            .flat_map(|line| word_re().find_iter(line))
            .map(|match_| String::from_utf8_lossy(match_.as_bytes()).into_owned())
            .collect();
        return Some(words.join("\n"));
    }
    None
}

/// The `_check_contents` name/mimetype part without the context and the post
/// processing (the pure core, used by the registered `_check_contents`).
///
/// Computes the mimetype, forces `text/plain` for xml-like mimetypes when the
/// context asks for it or the user may not write `ir.ui.view` records, and
/// defaults ``name`` from the binary filename or the res field.
pub(crate) async fn check_contents_impl(recs: &Records, mut values: Object) -> OdooResult<Object> {
    // raw = values.pop('db_datas', None); raw = values.get('raw', raw) or b''
    let db_datas = values.shift_remove("db_datas");
    let raw_value = values.get("raw").cloned().or(db_datas).unwrap_or(Value::Bool(false));
    let raw_value = if raw_value.is_truthy() { raw_value } else { Value::Null };
    // make sure we have a BinaryValue in raw (if we have data)
    let raw_field = recs.class().get_field("raw")?;
    let mut raw = raw_field.convert_to_cache(&raw_value, recs, true).await?;
    if !binary_is_truthy(&raw) {
        raw = empty_binary_value();
    }
    if binary_is_truthy(&raw) || values.contains_key("raw") {
        values.insert("raw".to_string(), raw.clone());
    }

    // if 'name' not in values and (filename := raw.filename or values.get('res_field'))
    if !values.contains_key("name") {
        let filename = binary_filename(&raw);
        let filename = if filename.is_empty() {
            values.get("res_field").cloned().unwrap_or(Value::Bool(false))
        } else {
            Value::from(filename)
        };
        if filename.is_truthy() {
            values.insert("name".to_string(), filename);
        }
    }
    let mimetype = compute_mimetype(&values)?;
    values.insert("mimetype".to_string(), Value::from(mimetype.as_str()));
    let xml_like = mimetype.contains("ht") // hta, html, xhtml, etc.
        || (mimetype.contains("xml") // other xml (svg, text/xml, etc)
            && !mimetype.starts_with("application/vnd.openxmlformats")); // exception for Office formats
    let context_plainxml = recs
        .env()
        .context()
        .get("attachments_mime_plainxml")
        .is_some_and(Value::is_truthy);
    let force_text = if !xml_like {
        false
    } else if context_plainxml {
        true
    } else {
        let ret = recs
            .model("ir.ui.view")
            .sudo(false)
            .call("has_access", &[v!("write")], &Object::new())
            .await?;
        !call_value(ret, "ir.ui.view.has_access")?.is_truthy()
    };
    if force_text {
        values.insert("mimetype".to_string(), Value::from("text/plain"));
    }
    // if not self.env.context.get('image_no_postprocess')
    let no_postprocess = recs
        .env()
        .context()
        .get("image_no_postprocess")
        .is_some_and(Value::is_truthy);
    if !no_postprocess {
        values = postprocess_contents_impl(recs, values).await?;
    }
    Ok(values)
}

/// `_postprocess_contents(values)`: resize oversized images, following the
/// `base.image_autoresize_*` config parameters.
pub(crate) async fn postprocess_contents_impl(
    recs: &Records,
    mut values: Object,
) -> OdooResult<Object> {
    let extensions = config_parameter_str(recs, "base.image_autoresize_extensions").await?;
    let extensions =
        if extensions.is_empty() { "png,jpeg,bmp,tiff".to_string() } else { extensions };
    let supported_subtype: Vec<&str> = extensions.split(',').collect();

    // assert 'mimetype' in values and 'datas' not in values, '_check_contents should handle that'
    if !values.contains_key("mimetype") || values.contains_key("datas") {
        return Err(OdooError::internal("_check_contents should handle that"));
    }
    let mimetype = values.get("mimetype").and_then(Value::as_str).unwrap_or_default().to_string();
    let Some((type_, subtype)) = mimetype.split_once('/') else {
        return Ok(values);
    };
    if type_ != "image" || !supported_subtype.contains(&subtype) {
        return Ok(values);
    }
    let raw = match values.get("raw") {
        Some(raw) if raw.is_truthy() => raw.clone(),
        _ => return Ok(values),
    };

    // Can be set to 0 to skip the resize
    let max_resolution = config_parameter_str(recs, "base.image_autoresize_max_px").await?;
    let max_resolution =
        if max_resolution.is_empty() { "1920x1920".to_string() } else { max_resolution };
    if odoo_tools::misc::str2bool(&Value::from(max_resolution.as_str()), Some(true))? {
        let bytes = binary_content(&raw).unwrap_or_default();
        // the `if not img.image` of the Python: the source is empty, an SVG,
        // or a WEBP (the cases `ImageProcess` refuses to decode)
        let not_an_image = bytes.is_empty()
            || bytes.first() == Some(&b'<')
            || odoo_tools::mimetypes::is_webp(bytes);
        if not_an_image {
            _logger().info("Post processing ignored : Empty source, SVG, or WEBP");
            return Ok(values);
        }
        let work: OdooResult<Option<Value>> = async {
            let mut img = odoo_tools::image::ImageProcess::new(bytes, false)?;
            // `w, h = img.image.size` -- the port decodes the image once more,
            // as `ImageProcess` carries no public size accessor
            let image = odoo_tools::image::binary_to_image(bytes)?;
            let (w, h) = (image.width(), image.height());
            let mut parts = max_resolution.split('x');
            let nw = parts
                .next()
                .and_then(|part| part.trim().parse::<u32>().ok())
                .ok_or_else(|| OdooError::internal(format!("invalid max_resolution {max_resolution:?}")))?;
            let nh = parts
                .next()
                .and_then(|part| part.trim().parse::<u32>().ok())
                .ok_or_else(|| OdooError::internal(format!("invalid max_resolution {max_resolution:?}")))?;
            if w > nw || h > nh {
                img.resize(nw, nh, false);
                let output = if subtype == "jpeg" {
                    // Do not affect PNGs color palette
                    let quality = config_parameter_int(recs, "base.image_autoresize_quality", 80).await?;
                    img.image_quality(quality as u8, "")?
                } else {
                    img.image_quality(0, "")?
                };
                if let Some(output) = output {
                    // BinaryBytes(output, filename=raw.filename)
                    return Ok(Some(binary_value(output, binary_filename(&raw))));
                }
            }
            Ok(None)
        }
        .await;
        match work {
            Ok(Some(new_raw)) => {
                values.insert("raw".to_string(), new_raw);
            }
            Ok(None) => {}
            // Catch error during test where we provide fake image
            Err(e) if e.is_user_error() => {
                // the exception can be lazy-translated, resolve it here
                _logger().info(format!("Post processing ignored : {e}"));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(values)
}

/// `_get_datas_related_values(data, mimetype)`: the column values derived from
/// the binary content: `file_size`, `checksum`, `index_content`, and the
/// storage location (`store_fname` in the filestore, or `db_datas` inline).
pub(crate) async fn get_datas_related_values_impl(
    recs: &Records,
    data: &Value,
    mimetype: &Value,
) -> OdooResult<Object> {
    let checksum = compute_checksum(binary_content(data).unwrap_or_default());
    let index_content = if binary_is_truthy(data) {
        // the `except TypeError` fallback of the Python (old `_index`
        // overrides without the checksum parameter) has no equivalent: the
        // port always passes the checksum
        match index_content(binary_content(data).unwrap_or_default(), mimetype.as_str().unwrap_or_default())
        {
            Some(text) => Value::from(text),
            None => Value::Null,
        }
    } else {
        Value::Bool(false)
    };
    let mut values = Object::new();
    values.insert(
        "file_size".to_string(),
        Value::Int(binary_content(data).map(|bytes| bytes.len()).unwrap_or(0) as i64),
    );
    values.insert("checksum".to_string(), Value::from(checksum.as_str()));
    values.insert("index_content".to_string(), index_content);
    values.insert("store_fname".to_string(), Value::Bool(false));
    values.insert("db_datas".to_string(), if binary_is_truthy(data) { data.clone() } else { Value::Bool(false) });
    if binary_is_truthy(data) && storage_of(recs).await? != "db" {
        values.insert("store_fname".to_string(), Value::from(file_fname(&checksum)));
        values.insert("db_datas".to_string(), Value::Bool(false));
    }
    Ok(values)
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5), in the Python file order.
// ---------------------------------------------------------------------------

super::method! {
    /// `_compute_raw(self)`: the content of the attachment -- read from the
    /// filestore when stored there, else from the `db_datas` column.
    pub async fn _compute_raw(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        for attach in recs.iter() {
            let store_fname = attach.get("store_fname").await?;
            let raw = if store_fname.is_truthy() {
                // attach._file_read() -- through the chain, storage engines override it
                call_value(attach.call("_file_read", &[], &Object::new()).await?, "_file_read")?
            } else {
                // BinaryBytes(attach.db_datas, filename=attach.name)
                let db_datas = attach.get("db_datas").await?;
                let name = attach.get("name").await?;
                binary_value(
                    binary_content(&db_datas).unwrap_or_default().to_vec(),
                    name.as_str().unwrap_or_default(),
                )
            };
            attach.set("raw", raw).await?;
        }
        Ok(Ret::None)
    }
}

super::method! {
    /// `_get_pdf_raw(self)`: the raw content of a pdf attachment, `False`
    /// otherwise.
    pub async fn _get_pdf_raw(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        recs.ensure_one()?;
        let type_ = recs.get("type").await?;
        if type_.as_str() != Some("binary") {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let mimetype = recs.get("mimetype").await?;
        if !mimetype.as_str().unwrap_or_default().starts_with("application/pdf") {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        Ok(Ret::Value(recs.get("raw").await?))
    }
}

super::method! {
    /// `_inverse_raw(self)`: write the content: compute the related columns,
    /// store the data in the filestore (or database), and garbage-collect the
    /// previous file.
    pub async fn _inverse_raw(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // OrderedSet() / {}
        let mut old_fnames: Vec<String> = Vec::new();
        let mut raw_map: Vec<(String, Value)> = Vec::new();

        for attach in recs.iter() {
            // compute the fields that depend on raw
            let raw_value = attach.get("raw").await?;
            let bin_data = if binary_is_truthy(&raw_value) { raw_value } else { empty_binary_value() };
            let mimetype = attach.get("mimetype").await?;
            let vals = get_datas_related_values_impl(recs, &bin_data, &mimetype).await?;

            // take current location in filestore to possibly garbage-collect it
            let store_fname = attach.get("store_fname").await?;
            let fname = store_fname.as_str().filter(|name| !name.is_empty()).map(str::to_string);
            if let Some(fname) = &fname {
                if !old_fnames.contains(fname) {
                    old_fnames.push(fname.clone());
                }
            }

            // write as superuser, as user probably does not have write access --
            // `super(IrAttachment, attach.sudo()).write(vals)`: the BaseModel write
            attach.sudo(true).write(vals).await?;
            if binary_is_truthy(&bin_data) {
                if let Some(fname) = &fname {
                    if !raw_map.iter().any(|(name, _)| name == fname) {
                        raw_map.push((fname.clone(), bin_data.clone()));
                    }
                }
            }
        }

        if !raw_map.is_empty() || !old_fnames.is_empty() {
            // before touching the filestore, prevent the GC from
            // running until the end of the transaction
            recs.lock_for_update(true).await?;
        }
        for fname in &old_fnames {
            if !raw_map.iter().any(|(name, _)| name == fname) {
                recs.call("_file_delete", &[v!(fname)], &Object::new()).await?;
            }
        }
        for (fname, raw) in raw_map {
            // with raw.open() as f: self._file_write(fname, f)
            recs.call("_file_write", &[v!(fname), raw], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

super::method! {
    /// `_get_datas_related_values(self, data, mimetype)`: the column values
    /// derived from the binary content.
    pub async fn _get_datas_related_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data: Value = p.get("data", Value::Null)?;
        let mimetype: Value = p.get("mimetype", Value::Null)?;
        p.done()?;
        let values = get_datas_related_values_impl(recs, &data, &mimetype).await?;
        Ok(Ret::Value(Value::Object(values)))
    }
}

super::method! {
    /// `_compute_checksum(self, bin_data)`: compute the checksum for the given
    /// bytes; an empty file has a checksum too (for caching).
    pub async fn _compute_checksum(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bin_data: Value = p.get("bin_data", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(v!(compute_checksum(binary_content(&bin_data).unwrap_or_default()))))
    }
}

super::method! {
    /// `_same_content(self, file1, file2)`: whether two binary values hold
    /// the same content (the Python compares two `io` streams chunk-wise; the
    /// port takes the values' bytes).
    pub async fn _same_content(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let file1: Value = p.get("file1", Value::Null)?;
        let file2: Value = p.get("file2", Value::Null)?;
        p.done()?;
        let mut cursor1 = std::io::Cursor::new(binary_content(&file1).unwrap_or_default());
        let mut cursor2 = std::io::Cursor::new(binary_content(&file2).unwrap_or_default());
        let same = same_content(&mut cursor1, &mut cursor2)
            .map_err(|e| OdooError::internal(format!("_same_content: {e}")))?;
        Ok(Ret::Value(Value::Bool(same)))
    }
}

super::method! {
    /// `_compute_mimetype(self, values)`: compute the mimetype of the given
    /// values.
    pub async fn _compute_mimetype(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Value = p.get("values", Value::Null)?;
        p.done()?;
        let object = values
            .as_object()
            .ok_or_else(|| OdooError::internal("_compute_mimetype expects a dict of values"))?;
        Ok(Ret::Value(v!(compute_mimetype(object)?)))
    }
}

super::method! {
    /// `_postprocess_contents(self, values)`: resize oversized images.
    pub async fn _postprocess_contents(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Value = p.get("values", Value::Null)?;
        p.done()?;
        let object = values
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_postprocess_contents expects a dict of values"))?;
        Ok(Ret::Value(Value::Object(postprocess_contents_impl(recs, object).await?)))
    }
}

super::method! {
    /// `_check_contents(self, values)`: normalize the content fields of a
    /// create/write: the `raw` binary value, the default ``name`` and the
    /// mimetype (forced to `text/plain` for xml-like content when needed).
    pub async fn _check_contents(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Value = p.get("values", Value::Null)?;
        p.done()?;
        let object = values
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_check_contents expects a dict of values"))?;
        Ok(Ret::Value(Value::Object(check_contents_impl(recs, object).await?)))
    }
}

super::method! {
    /// `_index(self, bin_data, file_type, checksum=None)`: compute the index
    /// content of the given binary data. This is an implementation of the
    /// unix command 'strings'; only computed for text types.
    pub async fn _index(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bin_data: Value = p.get("bin_data", Value::Null)?;
        let file_type: String = p.get("file_type", String::new())?;
        let _checksum: Option<String> = p.opt("checksum")?;
        p.done()?;
        Ok(Ret::Value(match index_content(binary_content(&bin_data).unwrap_or_default(), &file_type) {
            Some(text) => Value::from(text),
            None => Value::Null,
        }))
    }
}

super::method! {
    /// `get_serving_groups(self)`: an ir.attachment record may be used as a
    /// fallback in the http dispatch if its type field is set to "binary" and
    /// its url field is set as the request's url. Only the groups returned by
    /// this method are allowed to create and write on such records.
    pub async fn get_serving_groups(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(["base.group_system"])))
    }
}

/// The methods of this module, in the Python file order.
pub fn methods() -> Vec<Method> {
    vec![
        Method::new("_compute_raw", _compute_raw).depends(&["store_fname", "db_datas"]),
        Method::new("_get_pdf_raw", _get_pdf_raw),
        Method::new("_inverse_raw", _inverse_raw),
        Method::new("_get_datas_related_values", _get_datas_related_values),
        Method::new("_compute_checksum", _compute_checksum).model(),
        Method::new("_same_content", _same_content).model(),
        Method::new("_compute_mimetype", _compute_mimetype),
        Method::new("_postprocess_contents", _postprocess_contents).model(),
        Method::new("_check_contents", _check_contents).model(),
        Method::new("_index", _index).model(),
        Method::new("get_serving_groups", get_serving_groups).model(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `_compute_checksum`: the sha1 hexdigests (the values of
    /// `test_ir_attachment.py` setUp: `blob1_hash`, `blob2_hash`).
    #[test]
    fn test_compute_checksum() {
        assert_eq!(compute_checksum(b"blob1"), "749914fd3452fc10d36ed33cbbd8be1ab72b71a6");
        assert_eq!(compute_checksum(b"blob2"), "06a8a51a6489fc2bc982c534c9518f289089f375");
        // an empty file has a checksum too
        assert_eq!(compute_checksum(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(compute_checksum(&[]), compute_checksum(b""));
    }

    /// `_compute_mimetype`: explicit mimetype, name and url guesses, and the
    /// raw content guess (the expectations of `test_07_write_mimetype` and
    /// `test_08_neuter_xml_mimetype`, without the database part).
    #[test]
    fn test_compute_mimetype() {
        // the new mimetype should be the one given on write
        let values = vals! {"name": "a2", "raw": Value::binary(b"blob1"), "mimetype": "image/png"};
        assert_eq!(compute_mimetype(&values).unwrap(), "image/png");
        // should preserve office mime type
        let office = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
        let values = vals! {"name": "a3", "raw": Value::binary(b"blob1"), "mimetype": office};
        assert_eq!(compute_mimetype(&values).unwrap(), office);
        // should preserve office mime type (lowercase)
        let values =
            vals! {"name": "a4", "raw": Value::binary(b"blob1"), "mimetype": "Application/VND.OpenXMLformats-officedocument.wordprocessingml.document"};
        assert_eq!(compute_mimetype(&values).unwrap(), office);

        // guessed from the name
        let values = vals! {"name": "a.png"};
        assert_eq!(compute_mimetype(&values).unwrap(), "image/png");
        // guessed from the url, query string removed
        let values = vals! {"url": "http://example.org/static/style.css?unique=1"};
        assert_eq!(compute_mimetype(&values).unwrap(), "text/css");
        // guessed from the raw content (png magic number)
        let png: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
        let values = vals! {"raw": Value::binary(png)};
        assert_eq!(compute_mimetype(&values).unwrap(), "image/png");
        // the default
        let values = vals! {"name": "unknown-thing"};
        assert_eq!(compute_mimetype(&values).unwrap(), "application/octet-stream");
        assert_eq!(compute_mimetype(&Object::new()).unwrap(), "application/octet-stream");
    }

    /// `_index`: the printable-ascii runs of a text file, joined by newlines
    /// (the ported shape of `test_17_text_file_index_memory_optimization`).
    #[test]
    fn test_index_content() {
        // only words of 4+ printable ascii characters are kept ("ab" and
        // "yes" are shorter than 4)
        let data = b"hello\x00abcd\x00more text here\x01ab\x7fyes";
        assert_eq!(
            index_content(data, "text/plain").as_deref(),
            Some("hello\nabcd\nmore text here"),
        );
        // words are cut at non-printable boundaries, including the line ends
        assert_eq!(index_content(b"ab\nabcd", "text/plain").as_deref(), Some("abcd"));
        // line endings break the words
        assert_eq!(index_content(b"word\r\nword\r\n", "text/plain").as_deref(), Some("word\nword"));
        // long lines are read in chunks of DEFAULT_BUFFER_SIZE (the readline
        // limit of the Python): the chunking splits the indexed content of
        // such files, as the Python comment documents
        let long: Vec<u8> = b"a".repeat(9000);
        let indexed = index_content(&long, "text/plain").unwrap();
        assert_eq!(indexed.len(), 8192 + 1 + 808, "the two chunks index as two words");
        // only computed for text types
        assert_eq!(index_content(b"hello world", "application/pdf"), None);
        assert_eq!(index_content(b"hello world", ""), None);
    }

    /// `readlines`: the readline(size) chunking.
    #[test]
    fn test_readlines() {
        let lines: Vec<&[u8]> = readlines(b"one\ntwo\nthree", DEFAULT_BUFFER_SIZE).collect();
        assert_eq!(lines, vec![b"one\n".as_slice(), b"two\n".as_slice(), b"three".as_slice()]);
        // a line longer than the size is split (the Python readline cap)
        let long: Vec<u8> = std::iter::repeat(b'x').take(DEFAULT_BUFFER_SIZE + 10).collect();
        let lines: Vec<&[u8]> = readlines(&long, DEFAULT_BUFFER_SIZE).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].len(), DEFAULT_BUFFER_SIZE);
        assert_eq!(lines[1].len(), 10);
    }
}
