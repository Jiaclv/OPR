//! Port of the `WebAsset` classes of `odoo/addons/base/models/assetsbundle.py`
//! (unit base-assets): `WebAsset` ([`WebAssetBase`]), `JavascriptAsset`,
//! `XMLAsset` and `BinaryAsset`. The stylesheet classes live in the
//! [`super::stylesheets`] submodule.
//!
//! Python builds a class tree and the assets keep a reference to their bundle
//! (`self.bundle`); Rust has no inheritance, so every concrete asset embeds
//! [`WebAssetBase`] and the bundle fields the assets actually read are shared
//! through [`super::BundleRef`]. The `_fetch_content` / `content` /
//! `with_header` / `minify` overrides of the Python classes are the methods of
//! the concrete structs.

use std::io::Read as _;
use std::sync::Mutex;

use odoo::prelude::*;
use odoo_orm::records::Records;
use odoo_tools::constants::BINARY_EXTENSIONS;
use odoo_tools::js_transpiler::{is_odoo_module, transpile_javascript};
use odoo_tools::json::scriptsafe;
use odoo_tools::misc::file_open;
use odoo_tools::xml_utils::serialize;
use odoo_tools::xml_utils::tree::{self, XmlNode, XmlTree};

use super::{
    py_repr_str, ret_records, AssetsBundle, BundleRef, EXTENSIONS, PipelineError, PipelineResult,
};

/// The cached content of an asset: Python's `_content` attribute holds a
/// `str` for the text assets and raw `bytes` for `BinaryAsset`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AssetContent {
    Text(String),
    Binary(Vec<u8>),
}

/// The failure kinds of `WebAsset._fetch_content`, named after the Python
/// exceptions its `except` clauses map to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FetchFailure {
    /// `UnicodeDecodeError`
    UnicodeDecode,
    /// `OSError`
    OsError,
    /// the bare `except Exception`
    Other,
}

/// `WebAsset` (assetsbundle.py:765): the base class of every asset of a
/// bundle.
#[derive(Debug)]
pub struct WebAssetBase {
    /// `self.bundle` -- the bundle fields the asset can reach.
    pub(crate) bundle: BundleRef,
    /// `self.inline`: the content when the asset is inlined.
    pub(crate) inline: Option<String>,
    /// `self.url`.
    pub(crate) url: Option<String>,
    /// `self._filename`.
    pub(crate) filename: Option<String>,
    /// `self._last_modified`.
    last_modified: Mutex<Option<f64>>,
    /// `self._ir_attach`: the ir.attachment found by `stat`.
    ir_attach: Mutex<Option<Records>>,
    /// `self._content`: the cached content.
    content_cache: Mutex<Option<AssetContent>>,
    /// `self._id` and the `id` cached property.
    id: Mutex<Option<String>>,
    /// the `name` cached property.
    name: Mutex<Option<String>>,
    /// the `unique_descriptor` cached property.
    unique_descriptor: Mutex<Option<String>>,
}

impl WebAssetBase {
    /// `WebAsset.__init__` (assetsbundle.py:771).
    pub(crate) fn new(
        bundle: BundleRef,
        inline: Option<String>,
        url: Option<String>,
        filename: Option<String>,
        last_modified: Option<f64>,
    ) -> OdooResult<WebAssetBase> {
        // `if not inline and not url: raise Exception(...)`
        if inline.as_deref().map(str::is_empty).unwrap_or(true)
            && url.as_deref().map(str::is_empty).unwrap_or(true)
        {
            return Err(OdooError::internal(format!(
                "An asset should either be inlined or url linked, defined in bundle '{}'",
                bundle.name
            )));
        }
        Ok(WebAssetBase {
            bundle,
            inline,
            url,
            filename,
            last_modified: Mutex::new(last_modified),
            ir_attach: Mutex::new(None),
            content_cache: Mutex::new(None),
            id: Mutex::new(None),
            name: Mutex::new(None),
            unique_descriptor: Mutex::new(None),
        })
    }

    /// `WebAsset.generate_error` (assetsbundle.py:780): log the error and
    /// return ``'{msg!r} in file {self.url!r}'``.
    pub(crate) fn generate_error(&self, msg: &str) -> String {
        let msg = format!(
            "{} in file {}",
            py_repr_str(msg),
            py_repr_opt(self.url.as_deref())
        );
        // log it in the console in all cases.
        log::error!(target: super::LOGGER_TARGET, "{msg}");
        msg
    }

    /// the `id` cached property (assetsbundle.py:785).
    pub fn id(&self) -> String {
        self.id.lock().unwrap().get_or_insert_with(super::uuid4_str).clone()
    }

    /// the `unique_descriptor` cached property (assetsbundle.py:790):
    /// ``f'{self.url or self.inline},{self.last_modified}'``. The stylesheet
    /// assets override it (see [`super::stylesheets::StylesheetAsset`]); both
    /// share the same cache cell. The float is rendered like Python's
    /// `str(float)` (py_float_repr).
    pub(crate) async fn unique_descriptor(&self) -> PipelineResult<String> {
        if let Some(cached) = self.unique_descriptor_cached() {
            return Ok(cached);
        }
        let descriptor = format!(
            "{},{}",
            self.url_or_inline_display(),
            odoo::value::py_float_repr(self.last_modified().await?)
        );
        self.set_unique_descriptor(descriptor.clone());
        Ok(descriptor)
    }

    pub(crate) fn unique_descriptor_cached(&self) -> Option<String> {
        self.unique_descriptor.lock().unwrap().clone()
    }

    pub(crate) fn set_unique_descriptor(&self, descriptor: String) {
        *self.unique_descriptor.lock().unwrap() = Some(descriptor);
    }

    /// the `name` cached property (assetsbundle.py:794):
    /// ``'<inline asset>' if self.inline else self.url``. Python may return
    /// `None` here (rendered as `None` in the f-strings that use it); the port
    /// returns that rendering directly.
    pub fn name(&self) -> String {
        let mut cell = self.name.lock().unwrap();
        cell.get_or_insert_with(|| match self.inline_truthy() {
            Some(_) => "<inline asset>".to_string(),
            None => self.url.clone().unwrap_or_else(|| "None".to_string()),
        })
        .clone()
    }

    /// `if self.inline:` -- the truthiness of the inline content.
    pub(crate) fn inline_truthy(&self) -> Option<&str> {
        match self.inline.as_deref() {
            Some(inline) if !inline.is_empty() => Some(inline),
            _ => None,
        }
    }

    /// `if self.url:` -- the truthiness of the url.
    pub(crate) fn url_truthy(&self) -> Option<&str> {
        match self.url.as_deref() {
            Some(url) if !url.is_empty() => Some(url),
            _ => None,
        }
    }

    /// `if self._filename:` -- the truthiness of the filename (an empty
    /// filename is falsy, like in Python).
    pub(crate) fn filename_truthy(&self) -> Option<&str> {
        match self.filename.as_deref() {
            Some(filename) if !filename.is_empty() => Some(filename),
            _ => None,
        }
    }

    /// `self.url or self.inline`: the first truthy of the two. When both are
    /// falsy the Python value flows into an f-string, which renders `None`
    /// (and an empty string stays an empty string).
    pub(crate) fn url_or_inline_display(&self) -> String {
        match self.url_truthy() {
            Some(url) => url.to_string(),
            None => self.inline.clone().unwrap_or_else(|| "None".to_string()),
        }
    }

    /// `WebAsset.stat` (assetsbundle.py:798): resolve the url to an
    /// `ir.attachment`, unless the asset is inline, has a filename or was
    /// already resolved. Python catches `ValueError` (`ensure_one`) and raises
    /// `AssetNotFound`; the other errors propagate.
    pub(crate) async fn stat(&self) -> PipelineResult<()> {
        let has_attach = self
            .ir_attach
            .lock()
            .unwrap()
            .as_ref()
            .map(|attach| !attach.is_empty())
            .unwrap_or(false);
        if self.inline_truthy().is_none() && self.filename_truthy().is_none() && !has_attach {
            // Test url against ir.attachments
            let url = Value::from(self.url.clone());
            let ret = self
                .bundle
                .env
                .try_model("ir.attachment")?
                .sudo(true)
                .call("_get_serve_attachment", &[url], &Object::new())
                .await?;
            let attach = ret_records(ret, "_get_serve_attachment")?;
            if attach.ensure_one().is_err() {
                return Err(PipelineError::AssetNotFound(format!(
                    "Could not find {}",
                    self.name()
                )));
            }
            *self.ir_attach.lock().unwrap() = Some(attach);
        }
        Ok(())
    }

    /// the `last_modified` property (assetsbundle.py:807).
    pub(crate) async fn last_modified(&self) -> PipelineResult<f64> {
        let mut cached = *self.last_modified.lock().unwrap();
        if cached.is_none() {
            // most likely not a file or an attachment, skip it
            let _ = self.stat().await;
            if let Some(filename) = self.filename_truthy().filter(|_| self.bundle.is_debug_assets) {
                // usually _last_modified should be set except in debug=assets
                cached = Some(os_path_getmtime(filename)?);
            } else {
                let attach = self
                    .ir_attach
                    .lock()
                    .unwrap()
                    .clone()
                    .filter(|attach| !attach.is_empty());
                if let Some(attach) = attach {
                    // `self._ir_attach.write_date.timestamp()` -- Python reads
                    // the naive UTC datetime as local time; the port assumes
                    // UTC (see the status file).
                    let write_date = attach.get("write_date").await?;
                    cached = write_date.as_datetime().map(|dt| dt.and_utc().timestamp() as f64);
                }
            }
            // `if not self._last_modified: self._last_modified = -1`
            if cached.map(|value| value == 0.0).unwrap_or(true) {
                cached = Some(-1.0);
            }
            *self.last_modified.lock().unwrap() = cached;
        }
        Ok(cached.unwrap_or(-1.0))
    }

    pub(crate) fn content_cached(&self) -> Option<AssetContent> {
        self.content_cache.lock().unwrap().clone()
    }

    pub(crate) fn set_content(&self, content: AssetContent) {
        *self.content_cache.lock().unwrap() = Some(content);
    }

    /// `WebAsset._fetch_content` (assetsbundle.py:828): fetch content from
    /// file or database. Python wraps every failure into `AssetError` /
    /// `AssetNotFound` (its `except` clauses); so does the port.
    pub(crate) async fn fetch_content(&self) -> PipelineResult<String> {
        match self.fetch_content_inner().await {
            Ok(content) => Ok(content),
            Err(FetchFailure::UnicodeDecode) => Err(PipelineError::Asset(format!(
                "{} is not utf-8 encoded.",
                self.name()
            ))),
            Err(FetchFailure::OsError) => Err(PipelineError::AssetNotFound(format!(
                "File {} does not exist.",
                self.name()
            ))),
            Err(FetchFailure::Other) => Err(PipelineError::Asset(format!(
                "Could not get content for {}.",
                self.name()
            ))),
        }
    }

    async fn fetch_content_inner(&self) -> Result<String, FetchFailure> {
        // `self.stat()` -- its own AssetNotFound falls into the bare
        // `except Exception` below, like in Python.
        if self.stat().await.is_err() {
            return Err(FetchFailure::Other);
        }
        if let Some(filename) = self.filename_truthy() {
            // file_open(self._filename, 'r', filter_ext=EXTENSIONS)
            let mut file =
                file_open(filename, "r", &EXTENSIONS, &[]).map_err(|e| classify_file_open_error(&e))?;
            let mut content = String::new();
            match file.read_to_string(&mut content) {
                Ok(_) => Ok(content),
                // UnicodeDecodeError, then OSError for the other io errors
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Err(FetchFailure::UnicodeDecode),
                Err(_) => Err(FetchFailure::OsError),
            }
        } else {
            // `self._ir_attach.raw.decode()` -- an unset attachment would
            // raise AttributeError (the bare `except Exception`).
            let attach = self
                .ir_attach
                .lock()
                .unwrap()
                .clone()
                .filter(|attach| !attach.is_empty());
            let Some(attach) = attach else {
                return Err(FetchFailure::Other);
            };
            let raw = attach.get("raw").await.map_err(|_| FetchFailure::Other)?;
            match raw.as_binary() {
                Some(bytes) => match String::from_utf8(bytes.to_vec()) {
                    Ok(content) => Ok(content),
                    Err(_) => Err(FetchFailure::UnicodeDecode),
                },
                None => Err(FetchFailure::Other),
            }
        }
    }

    /// The ``\n/* {name} */\n{content}`` of `WebAsset.with_header`
    /// (assetsbundle.py:847); the concrete classes resolve `content` (their
    /// `content` property) and build on this.
    pub(crate) fn header(name: &str, content: &str) -> String {
        format!("\n/* {name} */\n{content}")
    }
}

/// `os.path.getmtime(filename)` (Python raises `OSError` for a missing file;
/// so does the port).
fn os_path_getmtime(filename: &str) -> PipelineResult<f64> {
    let modified = std::fs::metadata(filename)
        .map_err(|e| PipelineError::Odoo(OdooError::internal(format!("OSError: {e}"))))?
        .modified()
        .map_err(|e| PipelineError::Odoo(OdooError::internal(format!("OSError: {e}"))))?;
    Ok(modified
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64())
}

/// The errors of `odoo.tools.file_open`: `FileNotFoundError`/io errors are
/// `OSError` in Python (unsupported extensions are `ValueError`, i.e. the
/// bare `except Exception` branch).
fn classify_file_open_error(e: &OdooError) -> FetchFailure {
    let msg = e.to_string();
    if msg.starts_with("File not found:") || msg.starts_with("cannot open") {
        FetchFailure::OsError
    } else {
        FetchFailure::Other
    }
}

/// Python `repr(string)` for the `{...!r}` fields of the error messages.
pub(crate) fn py_repr_opt(value: Option<&str>) -> String {
    match value {
        Some(value) => py_repr_str(value),
        None => Value::Null.py_repr(),
    }
}

/// `JavascriptAsset` (assetsbundle.py:853).
#[derive(Debug)]
pub struct JavascriptAsset {
    pub(crate) base: WebAssetBase,
    /// `self._is_transpiled`.
    is_transpiled: Mutex<Option<bool>>,
    /// `self._converted_content`.
    converted_content: Mutex<Option<String>>,
}

impl JavascriptAsset {
    /// `JavascriptAsset.__init__` (assetsbundle.py:855).
    pub(crate) fn new(
        bundle: BundleRef,
        inline: Option<String>,
        url: Option<String>,
        filename: Option<String>,
        last_modified: Option<f64>,
    ) -> OdooResult<JavascriptAsset> {
        Ok(JavascriptAsset {
            base: WebAssetBase::new(bundle, inline, url, filename, last_modified)?,
            is_transpiled: Mutex::new(None),
            converted_content: Mutex::new(None),
        })
    }

    /// the `name` cached property -- the base one (assetsbundle.py:794).
    pub fn name(&self) -> String {
        self.base.name()
    }

    /// the `id` cached property -- the base one (assetsbundle.py:785).
    pub fn id(&self) -> String {
        self.base.id()
    }

    /// `JavascriptAsset.generate_error` (assetsbundle.py:860).
    pub fn generate_error(&self, msg: &str) -> String {
        let msg = self.base.generate_error(msg);
        format!("console.error({});", scriptsafe.dumps(&Value::from(msg)))
    }

    /// the `bundle_version` property (assetsbundle.py:864). Python reaches the
    /// bundle through `self.bundle`; the port takes it as a parameter.
    pub async fn bundle_version(&self, bundle: &AssetsBundle) -> OdooResult<String> {
        bundle.get_version("js").await
    }

    /// the `is_transpiled` property (assetsbundle.py:868).
    pub async fn is_transpiled(&self) -> OdooResult<bool> {
        {
            let cell = self.is_transpiled.lock().unwrap();
            if let Some(transpiled) = *cell {
                return Ok(transpiled);
            }
        }
        // `is_odoo_module(self.url, super().content)` -- the raw content. The
        // Python code passes `self.url`, which may be `None`; the transpiler
        // takes a `&str`, so a missing url is an empty one here.
        let content = self.raw_content().await?;
        let transpiled = is_odoo_module(self.base.url.as_deref().unwrap_or(""), &content);
        *self.is_transpiled.lock().unwrap() = Some(transpiled);
        Ok(transpiled)
    }

    /// the `content` property (assetsbundle.py:875): the transpiled content of
    /// the asset, or the raw content.
    pub async fn content(&self) -> PipelineResult<String> {
        let content = self.raw_content().await?;
        if self.is_transpiled().await? {
            let mut converted = self.converted_content.lock().unwrap();
            // `if not self._converted_content:` -- an empty content recomputes
            if converted.as_deref().map(str::is_empty).unwrap_or(true) {
                // Python passes `self.url`, possibly `None` (see
                // `is_transpiled`); the transpiler takes a `&str`.
                let transpiled =
                    transpile_javascript(self.base.url.as_deref().unwrap_or(""), &content)?;
                *converted = Some(transpiled);
            }
            return Ok(converted.clone().unwrap_or_default());
        }
        Ok(content)
    }

    /// `WebAsset.content` (the base property, assetsbundle.py:822) for this
    /// asset: the cached `_content`, else `inline`, else the content fetched
    /// by `JavascriptAsset._fetch_content` -- which never fails, since fetch
    /// errors become a `console.error(...)` line.
    pub async fn raw_content(&self) -> PipelineResult<String> {
        if let Some(AssetContent::Text(content)) = self.base.content_cached() {
            return Ok(content);
        }
        let content = match self.base.inline_truthy() {
            Some(inline) => inline.to_string(),
            None => self._fetch_content().await?,
        };
        self.base.set_content(AssetContent::Text(content.clone()));
        Ok(content)
    }

    /// `JavascriptAsset.minify` (assetsbundle.py:885): the minified content
    /// with its header, memoized on the cursor cache.
    pub async fn minify(&self) -> OdooResult<String> {
        // `self.bundle.env.cr.cache.setdefault('assets_js_transpiled', {})`
        let cache = self.base.bundle.env.cr().cache.clone();
        let last_modified = self.base.last_modified().await?;
        // Python key: `(self._filename, self.last_modified)`; the port renders
        // it as a string (the same rendering as the f-strings of the file)
        let cache_key = match self.base.filename_truthy() {
            Some(filename) if last_modified != 0.0 => {
                Some(format!("{filename}:{}", odoo::value::py_float_repr(last_modified)))
            }
            _ => None,
        };
        if let Some(key) = &cache_key {
            let hit = {
                let guard = cache.lock().unwrap();
                guard
                    .get("assets_js_transpiled")
                    .and_then(|cached| cached.get(key))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            if let Some(content) = hit {
                return Ok(content);
            }
        }
        let content = self.content().await?;
        let minified = rjsmin(&content)?;
        let content = self.with_header(Some(minified), true).await?;
        if let Some(key) = &cache_key {
            let mut guard = cache.lock().unwrap();
            let entry = guard
                .entry("assets_js_transpiled".to_string())
                .or_insert_with(|| Value::Object(Object::new()));
            if let Some(cached) = entry.as_object_mut() {
                cached.insert(key.clone(), Value::from(content.clone()));
            }
        }
        Ok(content)
    }

    /// `JavascriptAsset._fetch_content` (assetsbundle.py:898): the fetch
    /// errors become a `console.error(...)` line, like the Python `except`.
    async fn _fetch_content(&self) -> PipelineResult<String> {
        match self.base.fetch_content().await {
            Ok(content) => Ok(content),
            Err(e) if e.is_asset_error() => Ok(self.generate_error(&e.message())),
            Err(e) => Err(e),
        }
    }

    /// the `unique_descriptor` cached property -- the base one
    /// (assetsbundle.py:790).
    pub async fn unique_descriptor(&self) -> PipelineResult<String> {
        self.base.unique_descriptor().await
    }

    /// `JavascriptAsset.with_header` (assetsbundle.py:905): the plain header
    /// when `minimal`, else the debug box with the filepath and line count.
    pub async fn with_header(&self, content: Option<String>, minimal: bool) -> PipelineResult<String> {
        if minimal {
            // `super().with_header(content)` -- `WebAsset.with_header`
            let content = match content {
                Some(content) => content,
                None => self.content().await?,
            };
            return Ok(WebAssetBase::header(&self.base.name(), &content));
        }
        // format the header like
        //   /**************************
        //   *  Filepath: <asset_url>  *
        //   *  Lines: 42              *
        //   **************************/
        let content = content.ok_or_else(|| {
            PipelineError::Odoo(OdooError::internal(
                "JavascriptAsset.with_header(minimal=False) requires content (Python would raise AttributeError on None)",
            ))
        })?;
        let line_count = content.matches('\n').count();
        let lines = [
            format!("Filepath: {}", py_display_url(&self.base.url)),
            format!("Lines: {line_count}"),
        ];
        let length = lines.iter().map(String::len).max().unwrap_or(0);
        let mut parts = vec![String::new(), format!("/{}", "*".repeat(length + 5))];
        for line in &lines {
            parts.push(format!("*  {:<length$}  *", line, length = length));
        }
        parts.push(format!("{}{}", "*".repeat(length + 5), "/"));
        parts.push(content);
        Ok(parts.join("\n"))
    }
}

/// `rjsmin(self.content)` (assetsbundle.py:893): minify the JavaScript with
/// the Python `rjsmin` library, which has no equivalent in this workspace.
fn rjsmin(_content: &str) -> OdooResult<String> {
    todo!("TODO(port): assetsbundle.py:893 uses rjsmin.jsmin (Python library `rjsmin`, no Rust equivalent available in this workspace)")
}

/// `f"Filepath: {self.url}"` -- `None` renders as `None`.
pub(crate) fn py_display_url(url: &Option<String>) -> String {
    url.clone().unwrap_or_else(|| "None".to_string())
}

/// `XMLAsset` (assetsbundle.py:929).
#[derive(Debug)]
pub struct XMLAsset {
    pub(crate) base: WebAssetBase,
}

impl XMLAsset {
    /// `XMLAsset.__init__` -- the base constructor (assetsbundle.py:771).
    pub(crate) fn new(
        bundle: BundleRef,
        inline: Option<String>,
        url: Option<String>,
        filename: Option<String>,
        last_modified: Option<f64>,
    ) -> OdooResult<XMLAsset> {
        Ok(XMLAsset {
            base: WebAssetBase::new(bundle, inline, url, filename, last_modified)?,
        })
    }

    /// the `name` cached property -- the base one (assetsbundle.py:794).
    pub fn name(&self) -> String {
        self.base.name()
    }

    /// the `id` cached property -- the base one (assetsbundle.py:785).
    pub fn id(&self) -> String {
        self.base.id()
    }

    /// `XMLAsset._fetch_content` (assetsbundle.py:930): fetch, parse and
    /// normalize the XML. The fetch errors and the syntax errors go through
    /// `generate_error`, which raises `XMLAssetError`.
    async fn _fetch_content(&self) -> PipelineResult<String> {
        let content = match self.base.fetch_content().await {
            Ok(content) => content,
            // `except AssetError as e: return self.generate_error(str(e))`
            Err(e) if e.is_asset_error() => return Err(self.generate_error(&e.message())),
            Err(e) => return Err(e),
        };
        // parser = etree.XMLParser(ns_clean=True, remove_comments=True, resolve_entities=False)
        let tree = match XmlTree::parse_bytes(content.as_bytes()) {
            Ok(tree) => tree,
            // `except etree.XMLSyntaxError as e:` -- lxml gives `e.msg`; the
            // port's parser reports the whole error, which stands in for it.
            Err(e) => return Err(self.generate_error(&format!("Invalid XML template: {e}"))),
        };
        let Some(root) = tree.root_element() else {
            return Err(self.generate_error("Invalid XML template: no root element"));
        };
        // remove_comments=True -- the port's parser has no such flag.
        remove_comments(&root);
        // `if root.tag in ('templates', 'template'):`
        let tag = root.as_element().map(|element| tree::element_tag(&element));
        if matches!(tag.as_deref(), Some("templates") | Some("template")) {
            // `''.join(etree.tostring(el, encoding='unicode') for el in root)`
            let mut parts = Vec::new();
            for element in root.element_children() {
                parts.push(serialize::tostring(&element)?);
            }
            Ok(parts.join(""))
        } else {
            Ok(serialize::tostring(&root)?)
        }
    }

    /// `XMLAsset.generate_error` (assetsbundle.py:945): log, then raise
    /// `XMLAssetError`.
    pub fn generate_error(&self, msg: &str) -> PipelineError {
        PipelineError::XmlAsset(self.base.generate_error(msg))
    }

    /// the `unique_descriptor` cached property -- the base one
    /// (assetsbundle.py:790).
    pub async fn unique_descriptor(&self) -> PipelineResult<String> {
        self.base.unique_descriptor().await
    }

    /// the `bundle_version` property (assetsbundle.py:949).
    pub async fn bundle_version(&self, bundle: &AssetsBundle) -> OdooResult<String> {
        bundle.get_version("js").await
    }

    /// the `content` property -- the base property (assetsbundle.py:822) with
    /// this class's `_fetch_content`.
    pub async fn content(&self) -> PipelineResult<String> {
        if let Some(AssetContent::Text(content)) = self.base.content_cached() {
            return Ok(content);
        }
        let content = match self.base.inline_truthy() {
            Some(inline) => inline.to_string(),
            None => self._fetch_content().await?,
        };
        self.base.set_content(AssetContent::Text(content.clone()));
        Ok(content)
    }

    /// `XMLAsset.with_header` (assetsbundle.py:953).
    pub async fn with_header(&self, content: Option<String>) -> PipelineResult<String> {
        let content = match content {
            Some(content) => content,
            None => self.content().await?,
        };
        // format the header like
        //   <!--=========================-->
        //   <!--  Filepath: <asset_url>  -->
        //   <!--  Bundle: <name>         -->
        //   <!--  Lines: 42              -->
        //   <!--=========================-->
        let line_count = content.matches('\n').count();
        let lines = [
            format!("Filepath: {}", py_display_url(&self.base.url)),
            format!("Lines: {line_count}"),
        ];
        let length = lines.iter().map(String::len).max().unwrap_or(0);
        let mut parts = vec![
            String::new(),
            format!("<!--  {}  -->", "=".repeat(length)),
        ];
        for line in &lines {
            parts.push(format!("<!--  {:<length$}  -->", line, length = length));
        }
        parts.push(format!("<!--  {}  -->", "=".repeat(length)));
        parts.push(content);
        Ok(parts.join("\n"))
    }
}

/// `etree.XMLParser(remove_comments=True)`: the port's XML parser has no such
/// flag, so every comment node is removed from the parsed tree.
pub(crate) fn remove_comments(node: &XmlNode<'_>) {
    for child in node.raw_children() {
        if child.is_comment() {
            node.remove(&child);
        } else if child.is_element() {
            remove_comments(&child);
        }
    }
}

/// `BinaryAsset` (assetsbundle.py:1165).
#[derive(Debug)]
pub struct BinaryAsset {
    pub(crate) base: WebAssetBase,
    /// `self.extension`.
    pub extension: String,
    /// `self.definition_bundle`.
    pub definition_bundle: String,
}

impl BinaryAsset {
    /// `BinaryAsset.__init__` (assetsbundle.py:1166).
    pub(crate) fn new(
        bundle: BundleRef,
        definition_bundle: String,
        inline: Option<String>,
        url: Option<String>,
        filename: Option<String>,
        last_modified: Option<f64>,
    ) -> OdooResult<BinaryAsset> {
        let base = WebAssetBase::new(bundle, inline, url, filename.clone(), last_modified)?;
        // `self.extension = '' if '.' not in self._filename else self._filename.split('.')[-1]`
        let extension = match filename.as_deref() {
            Some(filename) if filename.contains('.') => {
                filename.rsplit('.').next().unwrap_or("").to_string()
            }
            Some(_) => String::new(),
            // Python: `'.' not in None` raises TypeError
            None => {
                return Err(OdooError::internal(
                    "TypeError: argument of type 'NoneType' is not iterable ('.' not in None)",
                ))
            }
        };
        Ok(BinaryAsset {
            base,
            extension,
            definition_bundle,
        })
    }

    /// the `name` cached property -- the base one (assetsbundle.py:794).
    pub fn name(&self) -> String {
        self.base.name()
    }

    /// the `id` cached property -- the base one (assetsbundle.py:785).
    pub fn id(&self) -> String {
        self.base.id()
    }

    /// `BinaryAsset._fetch_content` (assetsbundle.py:1171): the raw bytes.
    pub async fn _fetch_content(&self) -> PipelineResult<Vec<u8>> {
        let result: Result<Vec<u8>, FetchFailure> = async {
            // `self.stat()` -- its own AssetNotFound lands in the bare
            // `except Exception`, like in Python.
            if self.base.stat().await.is_err() {
                return Err(FetchFailure::Other);
            }
            if let Some(filename) = self.base.filename_truthy() {
                // file_open(self._filename, 'rb', filter_ext=BINARY_EXTENSIONS)
                let mut file = file_open(filename, "rb", &BINARY_EXTENSIONS, &[])
                    .map_err(|e| classify_file_open_error(&e))?;
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)
                    .map_err(|_| FetchFailure::OsError)?;
                Ok(bytes)
            } else {
                // `self._ir_attach.raw` -- an unset attachment is the bare
                // `except Exception` (AttributeError in Python).
                let attach = self
                    .base
                    .ir_attach
                    .lock()
                    .unwrap()
                    .clone()
                    .filter(|attach| !attach.is_empty());
                let Some(attach) = attach else {
                    return Err(FetchFailure::Other);
                };
                let raw = attach.get("raw").await.map_err(|_| FetchFailure::Other)?;
                match raw.as_binary() {
                    Some(bytes) => Ok(bytes.to_vec()),
                    None => Err(FetchFailure::Other),
                }
            }
        }
        .await;
        match result {
            Ok(bytes) => Ok(bytes),
            Err(FetchFailure::OsError) => Err(PipelineError::AssetNotFound(format!(
                "File {} does not exist.",
                self.base.name()
            ))),
            Err(_) => Err(PipelineError::Asset(format!(
                "Could not get content for {}.",
                self.base.name()
            ))),
        }
    }

    /// the `content` property -- the base property (assetsbundle.py:822) with
    /// this class's `_fetch_content`: the cached `_content`, else `inline`,
    /// else the raw bytes (Python returns `bytes` here).
    pub async fn content(&self) -> PipelineResult<Vec<u8>> {
        if let Some(AssetContent::Binary(bytes)) = self.base.content_cached() {
            return Ok(bytes);
        }
        let bytes = match self.base.inline_truthy() {
            Some(inline) => inline.as_bytes().to_vec(),
            None => self._fetch_content().await?,
        };
        self.base.set_content(AssetContent::Binary(bytes.clone()));
        Ok(bytes)
    }

    /// the `bundle_version` property (assetsbundle.py:1184).
    pub async fn bundle_version(&self, bundle: &AssetsBundle) -> OdooResult<String> {
        bundle.get_version("binary").await
    }

    /// `BinaryAsset.with_header` (assetsbundle.py:1188): binaries have no
    /// header, the content is returned unchanged (Python returns `None` when
    /// called without content).
    pub fn with_header(&self, content: Option<String>) -> Option<String> {
        content
    }

    /// the `unique_descriptor` cached property -- the base one
    /// (assetsbundle.py:790).
    pub async fn unique_descriptor(&self) -> PipelineResult<String> {
        self.base.unique_descriptor().await
    }
}

// (the tests follow)

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::test_support;

    /// `WebAsset.__init__` refuses an asset without inline content nor url
    /// (assetsbundle.py:777).
    #[test]
    fn init_requires_inline_or_url() {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let err = JavascriptAsset::new(bundle, None, None, None, None).unwrap_err();
        assert_eq!(
            err.to_string(),
            "An asset should either be inlined or url linked, defined in bundle 'test.bundle'"
        );
    }

    /// `WebAsset.generate_error` (assetsbundle.py:780) -- the base method,
    /// reached through the asset's base (the JavascriptAsset override wraps it
    /// in a `console.error`, tested below).
    #[test]
    fn generate_error_message() {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = JavascriptAsset::new(
            bundle,
            None,
            Some("/test_assetsbundle/static/x.js".to_string()),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            asset.base.generate_error("boom"),
            "'boom' in file '/test_assetsbundle/static/x.js'"
        );
    }

    /// `JavascriptAsset.generate_error` (assetsbundle.py:860): the message is
    /// wrapped in a `console.error(...)` call (json.scriptsafe dumps).
    #[test]
    fn js_generate_error_is_console_error() {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = JavascriptAsset::new(
            bundle,
            None,
            Some("/test_assetsbundle/static/x.js".to_string()),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            asset.generate_error("boom"),
            "console.error(\"'boom' in file '/test_assetsbundle/static/x.js'\");"
        );
    }

    /// `XMLAsset.generate_error` (assetsbundle.py:945) raises XMLAssetError.
    #[test]
    fn xml_generate_error_raises() {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = XMLAsset::new(
            bundle,
            None,
            Some("/test_assetsbundle/static/x.xml".to_string()),
            None,
            None,
        )
        .unwrap();
        let err = asset.generate_error("Template name is missing.");
        assert!(matches!(err, PipelineError::XmlAsset(_)));
        assert_eq!(
            err.message(),
            "'Template name is missing.' in file '/test_assetsbundle/static/x.xml'"
        );
    }

    /// `JavascriptAsset.with_header(minimal=False)` (assetsbundle.py:905).
    #[test]
    fn js_with_header_debug_box() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = JavascriptAsset::new(
            bundle,
            Some("var a=1;\nvar b=2;".to_string()),
            None,
            None,
            None,
        )
        .unwrap();
        // computed with the Python source: content.count('\n') = 1, lines =
        // ['Filepath: None', 'Lines: 1'], length = 14
        let header = asset
            .with_header(Some("var a=1;\nvar b=2;".to_string()), false)
            .await
            .unwrap();
        assert_eq!(
            header,
            "\n/*******************\n*  Filepath: None  *\n*  Lines: 1        *\n*******************/\nvar a=1;\nvar b=2;"
        );
        });
    }

    /// `XMLAsset.with_header` (assetsbundle.py:953).
    #[test]
    fn xml_with_header_box() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = XMLAsset::new(
            bundle,
            Some("<t t-name=\"x\"/>".to_string()),
            None,
            None,
            None,
        )
        .unwrap();
        let header = asset
            .with_header(Some("<t t-name=\"x\"/>".to_string()))
            .await
            .unwrap();
        assert_eq!(
            header,
            "\n<!--  ==============  -->\n<!--  Filepath: None  -->\n<!--  Lines: 0        -->\n<!--  ==============  -->\n<t t-name=\"x\"/>"
        );
        });
    }

    /// `WebAsset.with_header` (assetsbundle.py:847) -- the base header used by
    /// the stylesheet assets and the minimal js header.
    #[test]
    fn base_header() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = JavascriptAsset::new(bundle, Some("var a=1;".to_string()), None, None, None)
            .unwrap();
        // `with_header()` without content resolves `self.content` first
        assert_eq!(
            asset.with_header(None, true).await.unwrap(),
            "\n/* <inline asset> */\nvar a=1;"
        );
        });
    }

    /// `BinaryAsset.__init__` (assetsbundle.py:1166) computes the extension.
    #[test]
    fn binary_asset_extension() {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = BinaryAsset::new(
            bundle.clone(),
            "test.bundle".to_string(),
            None,
            Some("/test_assetsbundle/static/font.woff".to_string()),
            Some("test_assetsbundle/static/font.woff".to_string()),
            None,
        )
        .unwrap();
        assert_eq!(asset.extension, "woff");
        assert_eq!(asset.definition_bundle, "test.bundle");
        // no dot in the filename → empty extension
        let asset = BinaryAsset::new(
            bundle.clone(),
            String::new(),
            None,
            Some("/noext".to_string()),
            Some("noext".to_string()),
            None,
        )
        .unwrap();
        assert_eq!(asset.extension, "");
        // `BinaryAsset.with_header` returns the content unchanged
        assert_eq!(
            asset.with_header(Some("abc".to_string())),
            Some("abc".to_string())
        );
        assert_eq!(asset.with_header(None), None);
    }

    /// `WebAsset.last_modified` (assetsbundle.py:807): inline assets fall back
    /// to -1 without touching the database.
    #[test]
    fn inline_last_modified_is_minus_one() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = JavascriptAsset::new(bundle, Some("var a=1;".to_string()), None, None, None)
            .unwrap();
        assert_eq!(asset.base.last_modified().await.unwrap(), -1.0);
        // and the unique descriptor renders it like the Python f-string
        assert_eq!(
            asset.base.unique_descriptor().await.unwrap(),
            "var a=1;,-1.0"
        );
        });
    }

    /// `WebAsset.name` (assetsbundle.py:794).
    #[test]
    fn inline_name_and_url_name() {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let inline = JavascriptAsset::new(bundle.clone(), Some("var a=1;".to_string()), None, None, None)
            .unwrap();
        assert_eq!(inline.name(), "<inline asset>");
        let by_url = JavascriptAsset::new(
            bundle,
            Some(String::new()),
            Some("/x.js".to_string()),
            None,
            None,
        )
        .unwrap();
        assert_eq!(by_url.name(), "/x.js");
    }

    /// the `id` cached property (assetsbundle.py:785): stable and unique.
    #[test]
    fn asset_ids_are_stable_and_unique() {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = JavascriptAsset::new(bundle, Some("var a=1;".to_string()), None, None, None)
            .unwrap();
        let first = asset.id();
        assert_eq!(asset.id(), first);
        assert_eq!(first.len(), 36);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    }
}
