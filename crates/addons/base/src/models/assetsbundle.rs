//! Port of `odoo/addons/base/models/assetsbundle.py` (unit base-assets).
//!
//! The Python file defines no `models.Model` class: it is the asset-bundle
//! machinery used by `ir.qweb` (and exposed to the web controllers), so
//! [`defs`] stays empty. The class tree maps onto this module and its two
//! submodules:
//!
//! | Python class                             | Rust                                     |
//! |------------------------------------------|------------------------------------------|
//! | `AssetsBundle`                            | [`AssetsBundle`]                         |
//! | `WebAsset`                                | [`web_assets::WebAssetBase`]             |
//! | `JavascriptAsset`                         | [`web_assets::JavascriptAsset`]          |
//! | `XMLAsset`                                | [`web_assets::XMLAsset`]                 |
//! | `BinaryAsset`                             | [`web_assets::BinaryAsset`]              |
//! | `StylesheetAsset`, `PreprocessedCSS`,     | [`stylesheets::StylesheetAsset`] (one    |
//! | `SassStylesheetAsset`, `ScssStylesheetAsset`, | struct with a [`stylesheets::StylesheetKind`]) |
//! | `LessStylesheetAsset`                     |                                          |
//! | `CompileError`, `AssetError`, `AssetNotFound`, | [`PipelineError`]                    |
//! | `XMLAssetError`                           |                                          |
//!
//! Deviations from the Python file are listed in `porting/status/base-assets.md`.

// The unit crate compiles this file through a `#[path]` attribute, so the
// submodule files need their explicit path (relative to this file); in the
// real crate they resolve to the same `models/assetsbundle/` directory.
#[path = "assetsbundle/stylesheets.rs"]
pub mod stylesheets;
#[path = "assetsbundle/web_assets.rs"]
pub mod web_assets;

pub use stylesheets::{StylesheetAsset, StylesheetKind, compile_inline_scss};
pub use web_assets::{BinaryAsset, JavascriptAsset, XMLAsset};

use std::io::Write as _;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_tools::constants::{BINARY_EXTENSIONS, SCRIPT_EXTENSIONS, STYLE_EXTENSIONS};
use odoo_tools::json::scriptsafe;
use odoo_tools::misc::{file_path, find_in_path, OrderedSet};
use odoo_tools::sourcemap_generator::SourceMapGenerator;
use odoo_tools::xml_utils::serialize;
use odoo_tools::xml_utils::tree::{XmlNode, XmlTree};
use regex::{Captures, Regex};
use sha2::{Digest, Sha512};

use stylesheets::kind_of_extension;
use web_assets::{py_display_url, remove_comments, AssetContent};

/// `ANY_UNIQUE = '_' * 7` (assetsbundle.py:25).
pub const ANY_UNIQUE: &str = "_______";

/// `EXTENSIONS = (".js", ".css", ".scss", ".sass", ".less", ".xml")`
/// (assetsbundle.py:26) -- the `file_open` filter of the text assets.
pub const EXTENSIONS: [&str; 6] = [".js", ".css", ".scss", ".sass", ".less", ".xml"];

/// `TRACKED_BUNDLES = ['web.assets_web']` (assetsbundle.py:45).
pub const TRACKED_BUNDLES: [&str; 1] = ["web.assets_web"];

/// `rx_css_import = re.compile("(@import[^;{]+;?)", re.M)` (assetsbundle.py:41).
static RX_CSS_IMPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)(@import[^;{]+;?)").unwrap());

/// `rx_preprocess_imports` (assetsbundle.py:42).
static RX_PREPROCESS_IMPORTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(@import\s?['"]([^'"]+)['"](;?))"#).unwrap());

/// `rx_css_split = re.compile(r"\/\*\! ([a-f0-9-]+) \*\/")` (assetsbundle.py:43).
static RX_CSS_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/\*! ([a-f0-9-]+) \*/").unwrap());

/// The exceptions of the Python module (`AssetError`, `AssetNotFound`,
/// `XMLAssetError`, `CompileError`) plus the errors of the machinery below
/// them. Python catches `AssetError` (which `AssetNotFound` subclasses),
/// `XMLAssetError` and `CompileError` separately; [`PipelineError::is_asset_error`]
/// keeps that expressible. At the public method boundaries everything converts
/// to [`OdooError`] (the four exception classes become `OdooError::Internal`,
/// the Python `Exception`/`RuntimeError`).
#[derive(Debug, Clone, PartialEq)]
pub enum PipelineError {
    /// `AssetError`
    Asset(String),
    /// `AssetNotFound(AssetError)`
    AssetNotFound(String),
    /// `XMLAssetError`
    XmlAsset(String),
    /// `CompileError(RuntimeError)`
    Compile(String),
    /// Any other error: the ORM, the cursor, the file system...
    Odoo(OdooError),
}

/// The `Result` type of the asset pipeline.
pub type PipelineResult<T> = Result<T, PipelineError>;

impl PipelineError {
    /// `except AssetError`: `AssetError` and its `AssetNotFound` subclass.
    pub fn is_asset_error(&self) -> bool {
        matches!(self, PipelineError::Asset(_) | PipelineError::AssetNotFound(_))
    }

    /// `str(exception)` for the message-carrying variants.
    pub fn message(&self) -> String {
        match self {
            PipelineError::Asset(message)
            | PipelineError::AssetNotFound(message)
            | PipelineError::XmlAsset(message)
            | PipelineError::Compile(message) => message.clone(),
            PipelineError::Odoo(error) => error.to_string(),
        }
    }
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PipelineError::Asset(message)
            | PipelineError::AssetNotFound(message)
            | PipelineError::XmlAsset(message)
            | PipelineError::Compile(message) => f.write_str(message),
            PipelineError::Odoo(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for PipelineError {}

impl From<OdooError> for PipelineError {
    fn from(error: OdooError) -> PipelineError {
        PipelineError::Odoo(error)
    }
}

impl From<PipelineError> for OdooError {
    fn from(error: PipelineError) -> OdooError {
        match error {
            PipelineError::Odoo(error) => error,
            other => OdooError::internal(other.to_string()),
        }
    }
}

/// `Ret` → `Value`, for the model methods that return dynamic data.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!(
            "{what} returned a recordset where a value was expected"
        ))),
    }
}

/// `Ret` → `Records`, for the model methods that return a recordset.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!(
            "{what} did not return a recordset"
        ))),
    }
}

/// Python `repr(string)` for the `{...!r}` fields of this file's messages.
pub(crate) fn py_repr_str(value: &str) -> String {
    Value::from(value.to_string()).py_repr()
}

/// The logger name of the Python module (`_logger = logging.getLogger(__name__)`).
pub(crate) const LOGGER_TARGET: &str = "odoo.addons.base.models.assetsbundle";

/// `str(uuid.uuid4())` (assetsbundle.py:787) -- a random v4 uuid in its
/// hyphenated form, like Python's `str()`.
pub(crate) fn uuid4_str() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// `textwrap.dedent` (the Python stdlib function used by `js` and
/// `SassStylesheetAsset.get_source`; no equivalent in the port's crates), a
/// faithful port of `textwrap.dedent` -- whitespace-only lines are ignored for
/// the common margin, and the margin is removed from every line.
pub(crate) fn textwrap_dedent(text: &str) -> String {
    static WHITESPACE_ONLY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^[ \t]+$").unwrap());
    static LEADING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)(^[ \t]*)(?:[^ \t\n])").unwrap());

    // Look for the longest leading string of spaces and tabs common to all
    // lines.
    let stripped = WHITESPACE_ONLY.replace_all(text, "");
    let mut margin: Option<String> = None;
    for caps in LEADING.captures_iter(&stripped) {
        let indent = caps.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();
        match &margin {
            None => margin = Some(indent),
            Some(common) if indent.starts_with(common.as_str()) => {}
            Some(common) if common.starts_with(&indent) => margin = Some(indent),
            Some(common) => {
                // find the largest common string of the two indents (the
                // indents are made of spaces and tabs only, so bytes are
                // characters here)
                let mut end = indent.len().min(common.len());
                for ((index, x), y) in common.char_indices().zip(indent.chars()) {
                    if x != y {
                        end = index;
                        break;
                    }
                }
                margin = Some(common[..end].to_string());
            }
        }
    }
    match margin {
        Some(margin) if !margin.is_empty() => {
            // `text = re.sub(r'(?m)^' + margin, '', text)` -- the margin is
            // whitespace only, so it is literal in the pattern
            let pattern = Regex::new(&format!("(?m)^{margin}")).unwrap();
            pattern.replace_all(&stripped, "").into_owned()
        }
        _ => stripped.into_owned(),
    }
}

/// The bundle fields its assets reach through `self.bundle` in Python. The
/// Python assets keep a reference to the whole bundle; the port shares these
/// four fields instead (no reference cycle, same observable behavior).
#[derive(Clone, Debug)]
pub(crate) struct BundleRef {
    pub(crate) env: Environment,
    pub(crate) name: String,
    pub(crate) is_debug_assets: bool,
    pub(crate) css_errors: Arc<Mutex<Vec<String>>>,
}

/// A block of `xml()` (assetsbundle.py:469): "templates" or "extensions". The
/// Python version carries the parsed lxml elements; the port serializes every
/// element right away (the parsed trees are function-local), so the entries
/// hold the data `generate_xml_bundle` reads.
#[derive(Debug)]
pub enum XmlBlock {
    /// `{"type": "templates", "templates": [...]}` -- `(element, url, inherit_from)`
    Templates(Vec<XmlTemplate>),
    /// `{"type": "extensions", "extensions": OrderedDict}` -- the ordered
    /// mapping of the inherited template to its extension elements
    Extensions(Vec<(String, Vec<XmlExtension>)>),
}

/// One entry of a "templates" block: the t-name, the asset url, the inherited
/// template (if any) and the serialized element (`get_template`).
#[derive(Debug)]
pub struct XmlTemplate {
    pub name: String,
    pub url: Option<String>,
    pub inherit_from: Option<String>,
    pub template: String,
}

/// One entry of an "extensions" block.
#[derive(Debug)]
pub struct XmlExtension {
    pub url: Option<String>,
    pub template: String,
}

/// The content of a bundle to save: a `str` for the js/css/xml bundles and
/// `bytes` for the binary ones (Python passes either).
pub enum BundleContent {
    Text(String),
    Binary(Vec<u8>),
}

impl BundleContent {
    /// `'raw': content if self.has_binary else content.encode('utf8')`
    /// (assetsbundle.py:334).
    fn into_raw(self, has_binary: bool) -> Value {
        match (self, has_binary) {
            (BundleContent::Text(text), false) => Value::binary(text.into_bytes()),
            (BundleContent::Text(text), true) => Value::from(text),
            (BundleContent::Binary(bytes), _) => Value::binary(bytes),
        }
    }
}

/// `AssetsBundle` (assetsbundle.py:40).
pub struct AssetsBundle {
    /// The bundle fields its assets can reach (`self.bundle` in Python).
    shared: BundleRef,
    /// `self.javascripts`.
    pub javascripts: Vec<JavascriptAsset>,
    /// `self.templates`.
    pub templates: Vec<XMLAsset>,
    /// `self.stylesheets`.
    pub stylesheets: Vec<StylesheetAsset>,
    /// `self.binaries`.
    pub binaries: Vec<BinaryAsset>,
    /// `self.files`.
    pub files: Vec<Value>,
    /// `self.rtl`.
    pub rtl: bool,
    /// `self.assets_params`.
    pub assets_params: Object,
    /// `self.autoprefix`.
    pub autoprefix: bool,
    /// `self.has_css` (the `css` argument).
    pub has_css: bool,
    /// `self.has_js` (the `js` argument).
    pub has_js: bool,
    /// `self.has_binary` (the `binary` argument).
    pub has_binary: bool,
    /// `self._checksum_cache`.
    checksum_cache: Mutex<Object>,
    /// `self.external_assets`.
    pub external_assets: Vec<String>,
}

impl AssetsBundle {
    /// `AssetsBundle.__init__` (assetsbundle.py:47).
    ///
    /// :param name: bundle name
    /// :param files: files to be added to the bundle
    /// :param css: if css is True, the stylesheets files are added to the bundle
    /// :param js: if js is True, the javascript files are added to the bundle
    /// :param binary: if binary is True, the bundle IS the first file of the bundle
    ///
    /// Deviations: the environment is a required argument (Python falls back
    /// on `request.env`, which belongs to the HTTP layer), and the constructor
    /// is async because a css bundle that follows binaries calls
    /// `ir.qweb._get_asset_links`.
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        name: String,
        files: Vec<Value>,
        external_assets: Vec<String>,
        env: Environment,
        css: bool,
        js: bool,
        binary: bool,
        debug_assets: bool,
        rtl: bool,
        assets_params: Option<Object>,
        autoprefix: bool,
    ) -> OdooResult<AssetsBundle> {
        let mut bundle = AssetsBundle {
            shared: BundleRef {
                env,
                name,
                is_debug_assets: debug_assets,
                css_errors: Arc::new(Mutex::new(Vec::new())),
            },
            javascripts: Vec::new(),
            templates: Vec::new(),
            stylesheets: Vec::new(),
            binaries: Vec::new(),
            files: files.clone(),
            rtl,
            assets_params: assets_params.unwrap_or_default(),
            autoprefix,
            has_css: css,
            has_js: js,
            has_binary: binary,
            checksum_cache: Mutex::new(Object::new()),
            external_assets: Vec::new(),
        };

        bundle.external_assets = external_assets
            .into_iter()
            .filter(|url| {
                let extension = match url.rsplit_once('.') {
                    Some((_, extension)) => extension,
                    None => url.as_str(),
                };
                (css && STYLE_EXTENSIONS.contains(&extension))
                    || (js && SCRIPT_EXTENSIONS.contains(&extension))
            })
            .collect();

        // asset-wide html "media" attribute
        let mut css_urls: Option<Object> = None;
        for file in &files {
            let f = file.as_object().ok_or_else(|| {
                OdooError::internal("TypeError: asset file description must be a dict")
            })?;
            let url = f.str("url")?.to_string();
            let filename = f.str("filename")?.to_string();
            let inline = f.str("content")?.to_string();
            let last_modified = if bundle.shared.is_debug_assets {
                None
            } else {
                f.get("last_modified").and_then(Value::to_f64)
            };
            let extension = match url.rsplit_once('.') {
                Some((_, extension)) => extension.to_string(),
                None => url.clone(),
            };
            if css && !binary && STYLE_EXTENSIONS.contains(&extension.as_str()) {
                if css_urls.is_none() && !bundle.binaries.is_empty() {
                    // Required binaries must be BEFORE *css inside bundle
                    let mut urls = Object::new();
                    let mut definition_bundles: std::collections::HashMap<&str, Vec<usize>> =
                        std::collections::HashMap::new();
                    for (index, binary) in bundle.binaries.iter().enumerate() {
                        definition_bundles
                            .entry(binary.definition_bundle.as_str())
                            .or_default()
                            .push(index);
                    }
                    for (definition_bundle, bin_indexes) in &definition_bundles {
                        let ir_qweb = bundle
                            .shared
                            .env
                            .try_model("ir.qweb")?
                            .with_context(bundle.assets_params.clone());
                        let links = ret_value(
                            ir_qweb
                                .call("_get_asset_links", &[Value::from(*definition_bundle)], &vals! {"binary": true})
                                .await?,
                            "_get_asset_links",
                        )?;
                        let empty = Vec::new();
                        let link_values = links.as_array().unwrap_or(&empty);
                        for (link, &bin_index) in link_values.iter().zip(bin_indexes) {
                            // `css_urls.setdefault(bin.name, link)`
                            let name = bundle.binaries[bin_index].base.name();
                            urls
                                .entry(name)
                                .or_insert_with(|| Value::from(link.to_string()));
                        }
                    }
                    css_urls = Some(urls);
                }
                let css_params_urls = css_urls.clone().unwrap_or_default();
                let asset = StylesheetAsset::new(
                    bundle.shared.clone(),
                    kind_of_extension(&extension),
                    Some(inline.clone()),
                    Some(url.clone()),
                    Some(filename.clone()),
                    last_modified,
                    bundle.rtl,
                    bundle.autoprefix,
                    css_params_urls,
                )?;
                bundle.stylesheets.push(asset);
            }
            if js {
                if extension == "js" {
                    bundle.javascripts.push(JavascriptAsset::new(
                        bundle.shared.clone(),
                        Some(inline.clone()),
                        Some(url.clone()),
                        Some(filename.clone()),
                        last_modified,
                    )?);
                } else if extension == "xml" {
                    bundle.templates.push(XMLAsset::new(
                        bundle.shared.clone(),
                        Some(inline.clone()),
                        Some(url.clone()),
                        Some(filename.clone()),
                        last_modified,
                    )?);
                }
            }
            if (css || binary) && BINARY_EXTENSIONS.contains(&extension.as_str()) {
                let definition_bundle = f.str("definition_bundle")?.to_string();
                bundle.binaries.push(BinaryAsset::new(
                    bundle.shared.clone(),
                    definition_bundle,
                    Some(inline),
                    Some(url),
                    Some(filename),
                    last_modified,
                )?);
                // Mapping needs to be recomputed upon encountering new binaries
                css_urls = None;
            }
        }
        if bundle.has_binary && bundle.binaries.is_empty() {
            // `_logger.warning("Binary asset bundles requires a binary file: %r", BINARY_EXTENSIONS)`
            let extensions = BINARY_EXTENSIONS
                .iter()
                .map(|extension| format!("'{extension}'"))
                .collect::<Vec<_>>()
                .join(", ");
            log::warn!(
                target: LOGGER_TARGET,
                "Binary asset bundles requires a binary file: ({extensions},)"
            );
        }
        Ok(bundle)
    }

    /// `self.name`.
    pub fn name(&self) -> &str {
        &self.shared.name
    }

    /// `self.env`.
    pub fn env(&self) -> &Environment {
        &self.shared.env
    }

    /// `self.is_debug_assets`.
    pub fn is_debug_assets(&self) -> bool {
        self.shared.is_debug_assets
    }

    /// `self.css_errors`.
    pub fn css_errors(&self) -> MutexGuard<'_, Vec<String>> {
        self.shared.css_errors.lock().unwrap()
    }

    /// `get_links` (assetsbundle.py:125).
    ///
    /// :returns a list of tuple. a tuple can be (url, None) or (None, inlineContent)
    pub async fn get_links(&self) -> OdooResult<Vec<String>> {
        let mut response = Vec::new();

        if self.has_binary {
            for binary in &self.binaries {
                response.push(self.get_link(&binary.extension).await?);
            }
            return Ok(response);
        }

        if self.has_css && !self.stylesheets.is_empty() {
            response.push(self.get_link("css").await?);
        }

        if self.has_js && !self.javascripts.is_empty() {
            response.push(self.get_link("js").await?);
        }

        // `self.external_assets + response`
        Ok(self.external_assets.iter().cloned().chain(response).collect())
    }

    /// `get_link` (assetsbundle.py:144).
    pub async fn get_link(&self, asset_type: &str) -> OdooResult<String> {
        let use_debug = self.is_debug_assets() && !self.has_binary;
        let unique = if use_debug {
            "debug".to_string()
        } else {
            self.get_version(asset_type).await?
        };
        let extension = if use_debug {
            asset_type.to_string()
        } else {
            format!("min.{asset_type}")
        };
        self.get_asset_url(&unique, &extension, false).await
    }

    /// `get_version` (assetsbundle.py:150): the first 7 characters of the
    /// checksum.
    pub async fn get_version(&self, asset_type: &str) -> OdooResult<String> {
        let checksum = self.get_checksum(asset_type).await?;
        Ok(checksum[0..7].to_string())
    }

    /// `get_checksum` (assetsbundle.py:153).
    ///
    /// Not really a full checksum.
    /// We compute a SHA512/256 on the rendered bundle + combined linked files last_modified date
    pub async fn get_checksum(&self, asset_type: &str) -> OdooResult<String> {
        if let Some(cached) = self
            .checksum_cache
            .lock()
            .unwrap()
            .get(asset_type)
            .and_then(Value::as_str)
            .map(str::to_string)
        {
            return Ok(cached);
        }
        let mut descriptors: Vec<String> = Vec::new();
        if asset_type == "css" {
            // `assets = self.stylesheets + self.binaries`
            for asset in &self.stylesheets {
                descriptors.push(asset.unique_descriptor().await?);
            }
            for binary in &self.binaries {
                descriptors.push(binary.unique_descriptor().await?);
            }
        } else if asset_type == "js" {
            // `assets = self.javascripts + self.templates`
            for asset in &self.javascripts {
                descriptors.push(asset.unique_descriptor().await?);
            }
            for asset in &self.templates {
                descriptors.push(asset.unique_descriptor().await?);
            }
        } else if self.has_binary {
            // `for binary in self.binaries: if binary.extension == asset_type: ... else: []`
            for binary in &self.binaries {
                if binary.extension == asset_type {
                    descriptors.push(binary.unique_descriptor().await?);
                    break;
                }
            }
        } else {
            return Err(OdooError::internal(format!("Asset type {asset_type} not known")));
        }

        let unique_descriptor = descriptors.join(",");
        let digest = Sha512::digest(unique_descriptor.as_bytes());
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let checksum = hex[..64].to_string();
        self.checksum_cache
            .lock()
            .unwrap()
            .insert(asset_type.to_string(), Value::from(checksum.clone()));
        Ok(checksum)
    }

    /// `get_asset_url(self, unique=ANY_UNIQUE, extension='%', ignore_params=False)`
    /// (assetsbundle.py:178) -- the callers pass the defaults explicitly.
    pub async fn get_asset_url(&self, unique: &str, extension: &str, ignore_params: bool) -> OdooResult<String> {
        let direction = if self.is_css(extension) && self.rtl { ".rtl" } else { "" };
        let autoprefixed = if self.is_css(extension) && self.autoprefix { ".autoprefixed" } else { "" };
        let bundle_name = format!("{}{}{}.{}", self.name(), direction, autoprefixed, extension);
        let ret = self
            .env()
            .try_model("ir.asset")?
            .call(
                "_get_asset_bundle_url",
                &[
                    Value::from(bundle_name),
                    Value::from(unique),
                    Value::from(self.assets_params.clone()),
                    Value::from(ignore_params),
                ],
                &Object::new(),
            )
            .await?;
        Ok(ret_value(ret, "_get_asset_bundle_url")?.to_string())
    }

    /// `_unlink_attachments` (assetsbundle.py:184): unlinks attachments without
    /// actually calling unlink, so that the ORM cache is not cleared.
    ///
    /// Specifically, if an attachment is generated while a view is rendered, clearing the ORM cache
    /// could unload fields loaded with a sudo(), and expected to be readable by the view.
    /// Such a view would be website.layout when main_object is an ir.ui.view.
    pub async fn _unlink_attachments(&self, attachments: &Records) -> OdooResult<()> {
        // `set(attach.store_fname for attach in attachments if attach.store_fname)`
        let mut to_delete = std::collections::HashSet::new();
        for attach in attachments.iter() {
            let store_fname = attach.get("store_fname").await?;
            if store_fname.is_truthy() {
                to_delete.insert(store_fname.to_string());
            }
        }
        // `DELETE FROM {attachments._table} WHERE id IN (SELECT ... FOR NO KEY UPDATE SKIP LOCKED)`
        let table = attachments.model_name().replace('.', "_");
        let ids = attachments.int_ids()?;
        self.env().cr().execute(
            &format!(
                "DELETE FROM {table} WHERE id IN (\n            SELECT id FROM {table} WHERE id in %s FOR NO KEY UPDATE SKIP LOCKED\n        )"
            ),
            &[Value::Tuple(ids.into_iter().map(Value::Int).collect())],
        )
        .await?;
        for fpath in to_delete {
            attachments
                .call("_file_delete", &[Value::from(fpath)], &Object::new())
                .await?;
        }
        Ok(())
    }

    /// `is_css` (assetsbundle.py:198).
    pub fn is_css(&self, extension: &str) -> bool {
        matches!(extension, "css" | "min.css" | "css.map")
    }

    /// `_clean_attachments` (assetsbundle.py:201): takes care of deleting any
    /// outdated ir.attachment records associated to a bundle before saving a
    /// fresh one.
    ///
    /// When `extension` is js we need to check that we are deleting a different version (and not *any*
    /// version) because, as one of the creates in `save_attachment` can trigger a rollback, the
    /// call to `clean_attachments ` is made at the end of the method in order to avoid the rollback
    /// of an ir.attachment unlink (because we cannot rollback a removal on the filestore), thus we
    /// must exclude the current bundle.
    pub async fn _clean_attachments(&self, extension: &str, keep_url: &str) -> OdooResult<bool> {
        let to_clean_pattern = self.get_asset_url(ANY_UNIQUE, extension, false).await?;
        let domain = v!([
            v!(["url", "=like", to_clean_pattern.clone()]),
            v!(["url", "!=", keep_url]),
            v!(["public", "=", true]),
        ]);

        let attachments = self
            .env()
            .try_model("ir.attachment")?
            .sudo(true)
            .search(&domain, 0, None, None)
            .await?;
        // avoid to invalidate cache if it's already empty (mainly useful for test)
        if !attachments.is_empty() {
            log::info!(
                target: LOGGER_TARGET,
                "Deleting attachments {:?} (matching {}) because it was replaced with {}",
                attachments.int_ids()?,
                to_clean_pattern,
                keep_url
            );
            self._unlink_attachments(&attachments).await?;
            // clear_cache was removed
        }

        Ok(true)
    }

    /// `get_attachments` (assetsbundle.py:232): return the ir.attachment
    /// records for a given bundle. This method takes care of mitigating an
    /// issue happening when parallel transactions generate the same bundle:
    /// while the file is not duplicated on the filestore (as it is stored
    /// according to its hash), there are multiple ir.attachment records
    /// referencing the same version of a bundle. As we don't want to source
    /// multiple time the same bundle in our `to_html` function, we group our
    /// ir.attachment records by file name and only return the one with the max
    /// id for each group.
    ///
    /// :param extension: file extension (js, min.js, css)
    /// :param ignore_version: if ignore_version, the url contains a version => web/assets/%/name.extension
    ///                         (the second '%' corresponds to the version),
    ///                        else: the url contains a version equal to that of the self.get_version(type)
    ///                         => web/assets/self.get_version(type)/name.extension.
    pub async fn get_attachments(&self, extension: &str, ignore_version: bool) -> OdooResult<Records> {
        let extension_type = extension.rsplit('.').next().unwrap_or(extension);
        let unique = if ignore_version {
            ANY_UNIQUE.to_string()
        } else {
            let asset_type = if self.is_css(extension) {
                "css"
            } else if BINARY_EXTENSIONS.contains(&extension_type) {
                extension_type
            } else {
                "js"
            };
            self.get_version(asset_type).await?
        };
        let url_pattern = self.get_asset_url(&unique, extension, false).await?;
        let mut attachment_ids = self.attachment_ids_by_name(&url_pattern).await?;
        if attachment_ids.is_empty() && !ignore_version {
            let fallback_url_pattern = self.get_asset_url(&unique, extension, true).await?;
            let similar_attachment_ids = self.attachment_ids_by_name(&fallback_url_pattern).await?;
            if !similar_attachment_ids.is_empty() {
                let similar = self
                    .env()
                    .try_model("ir.attachment")?
                    .sudo(true)
                    .browse(similar_attachment_ids);
                log::info!(
                    target: LOGGER_TARGET,
                    "Found a similar attachment for {}, copying from {}",
                    url_pattern,
                    similar.get("url").await?.to_string()
                );
                let url = url_pattern;
                let values = vals!{
                    "name": similar.get("name").await?,
                    "mimetype": similar.get("mimetype").await?,
                    "res_model": "ir.ui.view",
                    "res_id": Value::from(false),
                    "type": "binary",
                    "public": true,
                    "raw": similar.get("raw").await?,
                    "url": url.clone(),
                };
                let attachment = self
                    .env()
                    .derived(Some(SUPERUSER_ID), None, None)?
                    .model("ir.attachment")
                    .create(vec![values])
                    .await?;
                attachment_ids = attachment.int_ids()?;
                self._clean_attachments(extension, &url).await?;
            }
        }
        Ok(self.env().try_model("ir.attachment")?.sudo(true).browse(attachment_ids))
    }

    /// The `SELECT max(id) ... GROUP BY name` query of `get_attachments`
    /// (assetsbundle.py:252).
    async fn attachment_ids_by_name(&self, url_pattern: &str) -> OdooResult<Vec<i64>> {
        let query = r#"
             SELECT max(id)
               FROM ir_attachment
              WHERE create_uid = %s
                AND url like %s
                AND res_model = 'ir.ui.view'
                AND res_id = 0
                AND public = true
           GROUP BY name
           ORDER BY name
        "#;
        self.env()
            .cr()
            .execute(query, &[Value::from(SUPERUSER_ID), Value::from(url_pattern)])
            .await?;
        let rows = self.env().cr().fetchall().await?;
        // `[r[0] for r in self.env.cr.fetchall()]`
        Ok(rows
            .into_iter()
            .filter_map(|row| row.into_iter().next().and_then(|value| value.to_i64()))
            .collect())
    }

    /// `save_attachment` (assetsbundle.py:294): record the given bundle in an
    /// ir.attachment and delete all other ir.attachments referring to this
    /// bundle (with the same name and extension).
    ///
    /// :param extension: extension of the bundle to be recorded
    /// :param content: bundle content to be recorded
    ///
    /// :return the ir.attachment records for a given bundle.
    pub async fn save_attachment(&self, extension: &str, content: BundleContent) -> OdooResult<Records> {
        // `assert self.has_binary or extension in (...)` -- an internal invariant
        if !(self.has_binary
            || matches!(
                extension,
                "js" | "min.js" | "js.map" | "css" | "min.css" | "css.map" | "xml" | "min.xml"
            ))
        {
            return Err(OdooError::internal(
                "assert self.has_binary or extension in ('js', 'min.js', 'js.map', 'css', 'min.css', 'css.map', 'xml', 'min.xml')",
            ));
        }

        // Set user direction in name to store two bundles
        // 1 for ltr and 1 for rtl, this will help during cleaning of assets bundle
        // and allow to only clear the current direction bundle
        // (this applies to css bundles only)
        let fname = format!("{}.{}", self.name(), extension);
        let mimetype = match extension {
            "woff" | "min.woff" => "font/woff",
            "woff2" | "min.woff2" => "font/woff2",
            "css" | "min.css" => "text/css",
            "xml" | "min.xml" => "text/xml",
            "js.map" | "css.map" => "application/json",
            _ => "application/javascript",
        };
        let version_type = if self.has_binary {
            extension.rsplit('.').next().unwrap_or(extension)
        } else if self.is_css(extension) {
            "css"
        } else {
            "js"
        };
        let unique = self.get_version(version_type).await?;
        let url = self.get_asset_url(&unique, extension, false).await?;
        let values = vals!{
            "name": fname,
            "mimetype": mimetype,
            "res_model": "ir.ui.view",
            "res_id": Value::from(false),
            "type": "binary",
            "public": true,
            "raw": content.into_raw(self.has_binary),
            "url": url.clone(),
        };
        // `ira.with_user(SUPERUSER_ID).create(values)`
        let attachment = self
            .env()
            .derived(Some(SUPERUSER_ID), None, None)?
            .model("ir.attachment")
            .create(vec![values])
            .await?;

        log::info!(
            target: LOGGER_TARGET,
            "Generating a new asset bundle attachment {} (id:{})",
            attachment.get("url").await?.to_string(),
            attachment.int_ids()?.first().cloned().unwrap_or_default()
        );

        self._clean_attachments(extension, &url).await?;

        // For end-user assets (common and backend), send a message on the bus
        // to invite the user to refresh their browser
        if self.env().contains_model("bus.bus") && TRACKED_BUNDLES.contains(&self.name()) {
            self.env()
                .try_model("bus.bus")?
                .call(
                    "_sendone",
                    &[v!("broadcast"), v!("bundle_changed"), v!({"server_version": odoo::release::VERSION})],
                    &Object::new(),
                )
                .await?;
            log::debug!(
                target: LOGGER_TARGET,
                "Asset Changed: bundle: {} -- version: {}",
                self.name(),
                unique
            );
        }

        Ok(attachment)
    }

    /// `js` (assetsbundle.py:353).
    pub async fn js(&self) -> OdooResult<Records> {
        let is_minified = !self.is_debug_assets();
        let extension = if is_minified { "min.js" } else { "js" };
        let mut js_attachment = self.get_attachments(extension, false).await?;

        if js_attachment.is_empty() {
            let mut template_bundle = String::new();
            if !self.templates.is_empty() {
                let templates = self.generate_xml_bundle().await?;
                template_bundle = textwrap_dedent(&format!(
                    r#"

                    /*******************************************
                    *  Templates                               *
                    *******************************************

                    odoo.define("{name}.bundle.xml", ["@web/core/templates"], function(require) {{
                        "use strict";
                        const {{ checkPrimaryTemplateParents, registerTemplate, registerTemplateExtension }} = require("@web/core/templates");
                        /* {name} */
                        {templates}
                    }});
                "#,
                    name = self.name(),
                    templates = templates,
                ));
            }

            if is_minified {
                let mut minified = Vec::new();
                for asset in &self.javascripts {
                    minified.push(asset.minify().await?);
                }
                let mut content_bundle = minified.join(";\n");
                content_bundle.push_str(&template_bundle);
                js_attachment = self
                    .save_attachment(extension, BundleContent::Text(content_bundle))
                    .await?;
            } else {
                js_attachment = self.js_with_sourcemap(Some(template_bundle)).await?;
            }
        }

        // `return js_attachment[0]`
        let first = js_attachment
            .iter()
            .next()
            .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
        Ok(first)
    }

    /// `js_with_sourcemap` (assetsbundle.py:385): create the ir.attachment
    /// representing the not-minified content of the bundleJS and create/modify
    /// the ir.attachment representing the linked sourcemap.
    ///
    /// :return ir.attachment representing the un-minified content of the bundleJS
    pub async fn js_with_sourcemap(&self, template_bundle: Option<String>) -> OdooResult<Records> {
        let sourcemap_attachment = {
            let existing = self.get_attachments("js.map", false).await?;
            if existing.is_empty() {
                self.save_attachment("js.map", BundleContent::Text(String::new()))
                    .await?
            } else {
                existing
            }
        };
        let source_root = source_root_of(
            &self.get_asset_url(ANY_UNIQUE, "%", false).await?,
        );
        let mut generator = SourceMapGenerator::new(Some(&source_root));
        let mut content_bundle_list: Vec<String> = Vec::new();
        let mut content_line_count: i64 = 0;
        let line_header: i64 = 5; // number of lines added by with_header()
        for asset in &self.javascripts {
            let transpiled = asset.is_transpiled().await?;
            let content = asset.content().await?;
            if transpiled {
                // '+ 3' corresponds to the 3 lines added at the beginning of the file during transpilation.
                // `asset._content` is the raw (untranspiled) content.
                generator.add_source(
                    asset.base.url.as_deref().unwrap_or(""),
                    &asset.raw_content().await?,
                    content_line_count,
                    line_header + 3,
                );
            } else {
                generator.add_source(
                    asset.base.url.as_deref().unwrap_or(""),
                    &content,
                    content_line_count,
                    line_header,
                );
            }

            content_bundle_list.push(asset.with_header(Some(content.clone()), false).await?);
            content_line_count += content.split('\n').count() as i64 + line_header;
        }

        let mut content_bundle = content_bundle_list.join(";\n");
        // `if template_bundle:` -- the empty bundle built by `js` is falsy
        if let Some(template_bundle) = template_bundle {
            if !template_bundle.is_empty() {
                content_bundle.push_str(&template_bundle);
            }
        }

        content_bundle.push_str(&format!(
            "\n\n//# sourceMappingURL={}",
            sourcemap_attachment.get("url").await?.to_string()
        ));
        let js_attachment = self
            .save_attachment("js", BundleContent::Text(content_bundle))
            .await?;

        // generator._file = js_attachment.url
        generator.set_file(&js_attachment.get("url").await?.to_string());
        sourcemap_attachment
            .write(vals! {"raw": Value::binary(generator.get_content())})
            .await?;

        Ok(js_attachment)
    }

    /// `generate_xml_bundle` (assetsbundle.py:428).
    pub async fn generate_xml_bundle(&self) -> OdooResult<String> {
        let mut content: Vec<String> = Vec::new();
        let blocks = match self.xml().await {
            Ok(blocks) => blocks,
            // `except XMLAssetError as e: content.append(f'throw new Error({json.dumps(str(e))});')`
            Err(error @ PipelineError::XmlAsset(_)) => {
                content.push(format!(
                    "throw new Error({});",
                    scriptsafe.dumps(&Value::from(error.message()))
                ));
                Vec::new()
            }
            Err(error) => return Err(error.into()),
        };

        let mut names = OrderedSet::new(Vec::<String>::new());
        let mut primary_parents = OrderedSet::new(Vec::<String>::new());
        let mut extension_parents = OrderedSet::new(Vec::<String>::new());
        for block in blocks {
            match block {
                XmlBlock::Templates(templates) => {
                    for template in templates {
                        if let Some(inherit_from) = template.inherit_from {
                            primary_parents.add(inherit_from);
                        }
                        names.add(template.name.clone());
                        content.push(format!(
                            "registerTemplate(\"{}\", `{}`, `{}`);",
                            template.name,
                            py_display_url(&template.url),
                            template.template
                        ));
                    }
                }
                XmlBlock::Extensions(extensions) => {
                    for (inherit_from, elements) in extensions {
                        extension_parents.add(inherit_from.clone());
                        for element in elements {
                            content.push(format!(
                                "registerTemplateExtension(\"{}\", `{}`, `{}`);",
                                inherit_from,
                                py_display_url(&element.url),
                                element.template
                            ));
                        }
                    }
                }
            }
        }

        // `missing_names_for_primary = primary_parents - names`
        let missing_names_for_primary: Vec<String> = primary_parents
            .iter()
            .filter(|name| !names.contains(name))
            .cloned()
            .collect();
        if !missing_names_for_primary.is_empty() {
            content.push(format!(
                "checkPrimaryTemplateParents({});",
                scriptsafe.dumps(&Value::from(missing_names_for_primary))
            ));
        }
        let missing_names_for_extension: Vec<String> = extension_parents
            .iter()
            .filter(|name| !names.contains(name))
            .cloned()
            .collect();
        if !missing_names_for_extension.is_empty() {
            content.push(format!(
                "console.error(\"Missing (extension) parent templates: {}\");",
                missing_names_for_extension.join(", ")
            ));
        }

        Ok(content.join("\n"))
    }

    /// `xml` (assetsbundle.py:469).
    ///
    /// Create a list of blocks. A block can have one of the two types "templates" or "extensions".
    /// A template with no parent or template with t-inherit-mode="primary" goes in a block of type "templates".
    /// A template with t-inherit-mode="extension" goes in a block of type "extensions".
    ///
    /// Used parsed attributes:
    /// * `t-name`: template name
    /// * `t-inherit`: inherited template name.
    /// * 't-inherit-mode':  'primary' or 'extension'.
    ///
    /// :return a list of blocks
    ///
    /// The Python version returns the parsed lxml elements and lets
    /// `generate_xml_bundle` serialize them (`get_template`); the port
    /// serializes every element right away (the parsed trees are
    /// function-local), so [`XmlBlock`] carries the same data as strings.
    pub async fn xml(&self) -> PipelineResult<Vec<XmlBlock>> {
        // parser = etree.XMLParser(ns_clean=True, recover=True, remove_comments=True)
        let mut blocks: Vec<XmlBlock> = Vec::new();
        // Python's current `block` dict: (index in blocks, is_extensions)
        let mut block: Option<(usize, bool)> = None;
        for asset in &self.templates {
            // Load content. (`asset.content` raises XMLAssetError for the
            // fetch errors, and Python only catches etree.ParseError here --
            // so it propagates.)
            let raw_content = asset.content().await?;
            let content = raw_content.trim();
            // `template = content if content.startswith('<odoo>') else f'<templates>{asset.content}</templates>'`
            let template = if content.starts_with("<odoo>") {
                raw_content.clone()
            } else {
                format!("<templates>{raw_content}</templates>")
            };
            let tree = match XmlTree::parse_bytes(template.as_bytes()) {
                Ok(tree) => tree,
                // `except etree.ParseError as e:` -- lxml reports `e.msg`; the
                // port's parser reports the whole error, which stands in.
                Err(error) => {
                    return Err(asset.generate_error(&format!("Could not parse file: {error}")))
                }
            };
            let Some(root) = tree.root_element() else {
                return Err(asset.generate_error("Could not parse file: no root element"));
            };
            remove_comments(&root);
            // Process every templates.
            for template_tree in root.element_children() {
                let template_name = template_tree.get("t-name").map(str::to_string);
                let inherit_from = template_tree.get("t-inherit").map(str::to_string);
                let mut inherit_mode: Option<String> = None;
                if inherit_from.is_some() {
                    inherit_mode = Some(
                        template_tree
                            .get("t-inherit-mode")
                            .unwrap_or("primary")
                            .to_string(),
                    );
                    if !matches!(inherit_mode.as_deref(), Some("primary") | Some("extension")) {
                        // `addon = asset.url.split('/')[1]`
                        let addon = asset
                            .base
                            .url
                            .as_deref()
                            .and_then(|url| url.split('/').nth(1))
                            .ok_or_else(|| {
                                PipelineError::Odoo(OdooError::internal(
                                    "IndexError: list index out of range (asset.url.split('/')[1])",
                                ))
                            })?;
                        // `self.env._('Invalid inherit mode. Module "%(module)s" and template
                        // name "%(template_name)s"', module=addon, template_name=template_name)`
                        let template_name_display =
                            template_name.clone().unwrap_or_else(|| "None".to_string());
                        return Err(asset.generate_error(&format!(
                            "Invalid inherit mode. Module \"{addon}\" and template name \"{template_name_display}\""
                        )));
                    }
                }
                if inherit_mode.as_deref() == Some("extension") {
                    if block.map(|(_, is_extensions)| !is_extensions).unwrap_or(true) {
                        blocks.push(XmlBlock::Extensions(Vec::new()));
                        block = Some((blocks.len() - 1, true));
                    }
                    // `block["extensions"].setdefault(inherit_from, [])` --
                    // inherit_from is set (and truthy) on this branch
                    let Some((index, _)) = block else { unreachable!() };
                    let XmlBlock::Extensions(extensions) = &mut blocks[index] else {
                        unreachable!()
                    };
                    let extension = XmlExtension {
                        url: asset.base.url.clone(),
                        template: get_template(&template_tree)?,
                    };
                    let inherit_from = inherit_from.unwrap_or_default();
                    match extensions.iter_mut().find(|(name, _)| *name == inherit_from) {
                        Some((_, entries)) => entries.push(extension),
                        None => extensions.push((inherit_from, vec![extension])),
                    }
                } else if template_name.as_deref().map(|name| !name.is_empty()).unwrap_or(false) {
                    if block.map(|(_, is_extensions)| is_extensions).unwrap_or(true) {
                        blocks.push(XmlBlock::Templates(Vec::new()));
                        block = Some((blocks.len() - 1, false));
                    }
                    let Some((index, _)) = block else { unreachable!() };
                    let XmlBlock::Templates(templates) = &mut blocks[index] else {
                        unreachable!()
                    };
                    templates.push(XmlTemplate {
                        name: template_name.unwrap_or_default(),
                        url: asset.base.url.clone(),
                        inherit_from,
                        template: get_template(&template_tree)?,
                    });
                } else {
                    return Err(asset.generate_error("Template name is missing."));
                }
            }
        }
        Ok(blocks)
    }

    /// `css` (assetsbundle.py:525). Python mutates the bundle's stylesheets in
    /// `preprocess_css`, so the port takes `&mut self` there as well.
    pub async fn css(&mut self) -> OdooResult<Records> {
        let is_minified = !self.is_debug_assets();
        let extension = if is_minified { "min.css" } else { "css" };
        let attachments = self.get_attachments(extension, false).await?;
        if !attachments.is_empty() {
            return Ok(attachments);
        }

        let mut css = self.preprocess_css(false, None).await?;
        if !self.css_errors().is_empty() {
            let error_message = self
                .css_errors()
                .join("\n")
                .replace('"', "\\\"")
                .replace('\n', "\\A")
                .replace('*', "\\*");
            let previous_attachment = self.get_attachments(extension, true).await?;
            let previous_css = if previous_attachment.is_empty() {
                String::new()
            } else {
                // `previous_attachment.raw.decode()`
                let raw = previous_attachment.get("raw").await?;
                String::from_utf8(raw.as_binary().map(<[u8]>::to_vec).unwrap_or_default()).map_err(
                    |_| OdooError::internal("UnicodeDecodeError: 'utf-8' codec can't decode"),
                )?
            };
            let css_error_message_header = "\n\n/* ## CSS error message ##*/";
            // `previous_css = previous_css.split(css_error_message_header)[0]`
            let previous_css = previous_css
                .split(css_error_message_header)
                .next()
                .unwrap_or("")
                .to_string();
            css = [
                previous_css,
                format!(
                    r##"
body::before {{
  font-weight: bold;
  content: "A css error occurred, using an old style to render this page";
  position: fixed;
  left: 0;
  bottom: 0;
  z-index: 100000000000;
  background-color: #C00;
  color: #DDD;
}}

css_error_message {{
  content: "{error_message}";
}}
"##,
                ),
            ]
            .join(css_error_message_header);
            return self.save_attachment(extension, BundleContent::Text(css)).await;
        }

        let mut matches: Vec<String> = Vec::new();
        // `re.sub(self.rx_css_import, lambda matchobj: matches.append(matchobj.group(0)) and '', css)`
        let css = RX_CSS_IMPORT
            .replace_all(&css, |caps: &Captures| {
                matches.push(caps.get(0).unwrap().as_str().to_string());
                String::new()
            })
            .into_owned();

        if is_minified {
            // move up all @import rules to the top
            matches.push(css);
            let css = matches.join("\n");
            return self.save_attachment(extension, BundleContent::Text(css)).await;
        }
        self.css_with_sourcemap(matches.join("\n")).await
    }

    /// `css_with_sourcemap` (assetsbundle.py:571): create the ir.attachment
    /// representing the not-minified content of the bundleCSS and
    /// create/modify the ir.attachment representing the linked sourcemap.
    ///
    /// :param content_import_rules: string containing all the @import rules to put at the beginning of the bundle
    /// :return ir.attachment representing the un-minified content of the bundleCSS
    pub async fn css_with_sourcemap(&self, content_import_rules: String) -> OdooResult<Records> {
        let sourcemap_attachment = {
            let existing = self.get_attachments("css.map", false).await?;
            if existing.is_empty() {
                self.save_attachment("css.map", BundleContent::Text(String::new()))
                    .await?
            } else {
                existing
            }
        };
        let debug_asset_url = self.get_asset_url("debug", "%", false).await?;
        let source_root = source_root_of(&debug_asset_url);
        let mut generator = SourceMapGenerator::new(Some(&source_root));

        // adds the @import rules at the beginning of the bundle
        let mut content_bundle_list = vec![content_import_rules.clone()];
        let mut content_line_count = content_import_rules.split('\n').count() as i64;
        for asset in &self.stylesheets {
            let asset_content = asset.content().await?;
            if !asset_content.is_empty() {
                let mut content = asset.with_header(Some(asset_content)).await?;
                if let Some(url) = asset.base.url.as_deref() {
                    generator.add_source(url, &content, content_line_count, 0);
                }
                // comments all @import rules that have been added at the beginning of the bundle
                content = RX_CSS_IMPORT
                    .replace_all(&content, |caps: &Captures| {
                        format!("/* {} */", caps.get(0).unwrap().as_str())
                    })
                    .into_owned();
                content_line_count += content.split('\n').count() as i64;
                content_bundle_list.push(content);
            }
        }

        let content_bundle = format!(
            "{}\n/*# sourceMappingURL={} */",
            content_bundle_list.join("\n"),
            sourcemap_attachment.get("url").await?.to_string()
        );
        let css_attachment = self
            .save_attachment("css", BundleContent::Text(content_bundle))
            .await?;

        // generator._file = css_attachment.url
        generator.set_file(&css_attachment.get("url").await?.to_string());
        sourcemap_attachment
            .write(vals! {"raw": Value::binary(generator.get_content())})
            .await?;

        Ok(css_attachment)
    }

    /// `preprocess_css` (assetsbundle.py:611).
    ///
    /// Checks if the bundle contains any sass/less content, then compiles it to css.
    /// If user language direction is Right to Left then consider css files to call run_rtlcss,
    /// css files are also stored in ir.attachment after processing done by rtlcss.
    /// Returns the bundle's flat css.
    pub async fn preprocess_css(&mut self, debug: bool, old_attachments: Option<&Records>) -> OdooResult<String> {
        let _ = debug;
        if !self.stylesheets.is_empty() {
            let mut compiled = String::new();
            for kind in [StylesheetKind::Sass, StylesheetKind::Scss, StylesheetKind::Less] {
                let indexes: Vec<usize> = self
                    .stylesheets
                    .iter()
                    .enumerate()
                    .filter(|(_, asset)| asset.kind == kind)
                    .map(|(index, _)| index)
                    .collect();
                if indexes.is_empty() {
                    continue;
                }
                let mut sources = Vec::new();
                for index in &indexes {
                    sources.push(self.stylesheets[*index].get_source().await?);
                }
                let source = sources.join("\n");
                // `compiled += self.compile_css(assets[0].compile, source)`
                let first = &self.stylesheets[indexes[0]];
                compiled.push_str(&self.compile_css(&|source| first.compile(source), &source)?);
            }

            if self.autoprefix {
                compiled = self.autoprefix_css(&compiled);
            }

            // We want to run rtlcss on normal css, so merge it in compiled
            if self.rtl {
                let mut sources = Vec::new();
                for asset in &self.stylesheets {
                    if !asset.kind.is_preprocessed() {
                        sources.push(asset.get_source().await?);
                    }
                }
                compiled.push_str(&sources.join("\n"));
                compiled = self.run_rtlcss(&compiled)?;
            }

            if self.css_errors().is_empty() && old_attachments.is_some() {
                self._unlink_attachments(old_attachments.unwrap()).await?;
                // old_attachments = None -- it is not used afterwards
            }

            let mut fragments = split_with_captures(&RX_CSS_SPLIT, &compiled);
            // `at_rules = fragments.pop(0)`
            let at_rules = if fragments.is_empty() {
                String::new()
            } else {
                fragments.remove(0)
            };
            if !at_rules.is_empty() {
                // Sass and less moves @at-rules to the top in order to stay css 2.1 compatible
                self.stylesheets
                    .insert(0, StylesheetAsset::new_inline(self.shared.clone(), at_rules)?);
            }
            while !fragments.is_empty() {
                let asset_id = fragments.remove(0);
                if fragments.is_empty() {
                    // Python: the second `fragments.pop(0)` raises IndexError
                    return Err(OdooError::internal(
                        "IndexError: pop from empty list (odd css fragment list)",
                    ));
                }
                let content = fragments.remove(0);
                let asset = self
                    .stylesheets
                    .iter_mut()
                    .find(|asset| asset.base.id() == asset_id)
                    .ok_or_else(|| {
                        OdooError::internal(format!(
                            "StopIteration: no stylesheet asset with id {asset_id}"
                        ))
                    })?;
                // `asset._content = fragments.pop(0)`
                asset.base.set_content(AssetContent::Text(content));
            }
        }

        let mut minified = Vec::new();
        for asset in &self.stylesheets {
            minified.push(asset.minify().await?);
        }
        Ok(minified.join("\n"))
    }

    /// `compile_css` (assetsbundle.py:651): sanitizes @import rules, removes
    /// duplicates @import rules, then compile. The compiler is the `compile`
    /// method of the first asset of the compiled kind.
    pub fn compile_css(
        &self,
        compiler: &dyn Fn(&str) -> PipelineResult<String>,
        source: &str,
    ) -> PipelineResult<String> {
        let mut imports: Vec<String> = Vec::new();
        // sanitize(matchobj) -- `re.sub(self.rx_preprocess_imports, sanitize, source)`
        let source = RX_PREPROCESS_IMPORTS
            .replace_all(source, |caps: &Captures| {
                let reference = caps.get(2).map(|m| m.as_str()).unwrap_or("");
                let line = format!(
                    "@import \"{}\"{}",
                    reference,
                    caps.get(3).map(|m| m.as_str()).unwrap_or("")
                );
                if !reference.contains('.')
                    && !imports.contains(&line)
                    && !reference.starts_with('.')
                    && !reference.starts_with('/')
                    && !reference.starts_with('~')
                {
                    imports.push(line.clone());
                    return line;
                }
                let msg = format!(
                    "Local import '{}' is forbidden for security reasons. Please remove all @import {{your_file}} imports in your custom files. In Odoo you have to import all files in the assets, and not through the @import statement.",
                    reference
                );
                log::warn!(target: LOGGER_TARGET, "{}", msg);
                self.css_errors().push(msg);
                String::new()
            })
            .into_owned();

        match compiler(&source) {
            // `except CompileError as e: return handle_compile_error(e, source=source)`
            Err(PipelineError::Compile(message)) => {
                let error = self.get_preprocessor_error(&message, Some(&source));
                log::warn!(target: LOGGER_TARGET, "{}", error);
                self.css_errors().push(error);
                Ok(String::new())
            }
            other => other.map(|compiled| compiled.trim().to_string()),
        }
    }

    /// `autoprefix_css` (assetsbundle.py:678).
    pub fn autoprefix_css(&self, source: &str) -> String {
        let mut compiled = source.trim().to_string();

        // Post process the produced css to add required vendor prefixes here
        for (pattern, replacement) in AUTOPREFIX_RULES.iter() {
            compiled = pattern.replace_all(&compiled, *replacement).into_owned();
        }

        compiled
    }

    /// `run_rtlcss` (assetsbundle.py:694): run the source through the external
    /// `rtlcss` command. Python runs it through `subprocess.Popen` and blocks
    /// on `communicate`; the port blocks on `std::process::Command` the same
    /// way.
    pub fn run_rtlcss(&self, source: &str) -> OdooResult<String> {
        // `os.name == 'nt'` is a platform property; so is `cfg!(windows)`.
        let rtlcss = if cfg!(windows) {
            find_in_path("rtlcss.cmd")
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "rtlcss".to_string())
        } else {
            "rtlcss".to_string()
        };

        let config = file_path("base/data/rtlcss.json", &[], &[], true)?;
        let config = config.to_string_lossy().into_owned();

        let mut child = match std::process::Command::new(&rtlcss)
            .args(["-c", &config, "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => {
                // Check the presence of rtlcss, if rtlcss not available then we should return normal less file
                let version_probe = std::process::Command::new("rtlcss")
                    .arg("--version")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn();
                if version_probe.is_err() {
                    log::warn!(
                        target: LOGGER_TARGET,
                        "You need https://rtlcss.com/ to convert css file to right to left compatiblity. Use: npm install -g rtlcss"
                    );
                    return Ok(source.to_string());
                }

                let msg = format!("Could not execute command {}", py_repr_str(&rtlcss));
                log::error!(target: LOGGER_TARGET, "{}", msg);
                self.css_errors().push(msg);
                return Ok(String::new());
            }
        };

        // `out, err = rtlcss.communicate(input=source)`
        let mut stdin = child.stdin.take().unwrap();
        let source_bytes = source.as_bytes().to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&source_bytes);
        });
        let output = child
            .wait_with_output()
            .map_err(|e| OdooError::internal(format!("OSError: {e}")))?;
        let _ = writer.join();
        let out = String::from_utf8_lossy(&output.stdout).into_owned();
        let err = String::from_utf8_lossy(&output.stderr).into_owned();
        let returncode = output.status.code().unwrap_or(-1);

        // `if rtlcss.returncode or (source and not out):`
        if returncode != 0 || (!source.is_empty() && out.is_empty()) {
            let error = if returncode != 0 {
                let stderr = if err.is_empty() {
                    format!("Process exited with return code {returncode}")
                } else {
                    err
                };
                self.get_rtlcss_error(&stderr, Some(source))
            } else {
                "rtlcss: error processing payload\n".to_string()
            };
            log::warn!(target: LOGGER_TARGET, "{}", error);
            self.css_errors().push(error);
            return Ok(String::new());
        }
        Ok(out.trim().to_string())
    }

    /// `get_preprocessor_error` (assetsbundle.py:733): improve and remove
    /// sensitive information from sass/less compilator error messages.
    pub fn get_preprocessor_error(&self, stderr: &str, source: Option<&str>) -> String {
        let _ = source;
        let mut error = stderr
            .split("Load paths")
            .next()
            .unwrap_or("")
            .replace("  Use --trace for backtrace.", "");
        if error.contains("Cannot load compass") {
            error += "Maybe you should install the compass gem using this extra argument:\n\n    $ sudo gem install compass --pre\n";
        }
        error += &format!(
            "This error occurred while compiling the bundle '{}' containing:",
            self.name()
        );
        for asset in &self.stylesheets {
            if asset.kind.is_preprocessed() {
                error += &format!(
                    "\n    - {}",
                    match asset.base.url.as_deref() {
                        Some(url) if !url.is_empty() => url,
                        _ => "<inline sass>",
                    }
                );
            }
        }
        error
    }

    /// `get_rtlcss_error` (assetsbundle.py:745): improve and remove sensitive
    /// information from sass/less compilator error messages.
    pub fn get_rtlcss_error(&self, stderr: &str, source: Option<&str>) -> String {
        let _ = source;
        let error = stderr
            .split("Load paths")
            .next()
            .unwrap_or("")
            .replace("  Use --trace for backtrace.", "");
        format!(
            "{error}This error occurred while compiling the bundle {} containing:",
            py_repr_str(self.name())
        )
    }

    /// `bin` (assetsbundle.py:751).
    pub async fn bin(&self, extension: &str) -> OdooResult<Records> {
        for binary in &self.binaries {
            let base_ext = binary.extension.as_str();
            if base_ext != extension {
                continue;
            }
            let is_minified = !self.is_debug_assets();
            let bundle_extension = if is_minified {
                format!("min.{base_ext}")
            } else {
                base_ext.to_string()
            };
            let attachments = self.get_attachments(&bundle_extension, false).await?;
            if !attachments.is_empty() {
                return Ok(attachments);
            }
            let content = binary._fetch_content().await?;
            return self
                .save_attachment(&bundle_extension, BundleContent::Binary(content))
                .await;
        }
        Ok(self.env().try_model("ir.attachment")?)
    }
}

/// The `"/".join([".." for i in range(0, len(url.split("/")) - 2)]) + "/"` of
/// the sourcemap generators (assetsbundle.py:395, 583).
fn source_root_of(url: &str) -> String {
    let depth = (url.split('/').count() as i64 - 2).max(0) as usize;
    format!("{}/", vec![".."; depth].join("/"))
}

/// Python `re.split` with capturing groups: the captured groups are part of
/// the result (`rx_css_split.split(compiled)` of `preprocess_css`); the
/// `regex` crate has no such split.
fn split_with_captures(pattern: &Regex, text: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut last = 0;
    for caps in pattern.captures_iter(text) {
        let whole = caps.get(0).unwrap();
        parts.push(text[last..whole.start()].to_string());
        for group in caps.iter().skip(1).flatten() {
            parts.push(group.as_str().to_string());
        }
        last = whole.end();
    }
    parts.push(text[last..].to_string());
    parts
}

/// The vendor-prefixing rules of `autoprefix_css` (assetsbundle.py:682-690),
/// with the Python `\1`-style backreferences turned into the `$1` of the
/// `regex` crate.
static AUTOPREFIX_RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            Regex::new(r"[ \t]\b(appearance: (\w+);)").unwrap(),
            r"-webkit-appearance: $2; -moz-appearance: $2; $1",
        ),
        // Most of those are only useful for wkhtmltopdf (some for old PhantomJS)
        // (`${2}` delimits the group reference, or `$2box` would name a group)
        (
            Regex::new(r"[ \t]\b(display: ((?:inline-)?)flex((?: ?!important)?);)").unwrap(),
            r"display: -webkit-${2}box$3; display: -webkit-${2}flex$3; $1",
        ),
        (
            Regex::new(r"[ \t]\b(justify-content: flex-(\w+)((?: ?!important)?);)").unwrap(),
            r"-webkit-box-pack: $2$3; $1",
        ),
        (
            Regex::new(r"[ \t]\b(flex-flow: (\w+ \w+);)").unwrap(),
            r"-webkit-flex-flow: $2; $1",
        ),
        (
            Regex::new(r"[ \t]\b(flex-direction: (column);)").unwrap(),
            r"-webkit-box-orient: vertical; -webkit-box-direction: normal; -webkit-flex-direction: $2; $1",
        ),
        (
            Regex::new(r"[ \t]\b(flex-wrap: (\w+);)").unwrap(),
            r"-webkit-flex-wrap: $2; $1",
        ),
        (
            Regex::new(r"[ \t]\b(flex: ((\d)+ \d+ (?:\d+|auto));)").unwrap(),
            r"-webkit-box-flex: $3; -webkit-flex: $2; $1",
        ),
    ]
});

/// The `get_template` inner function of `generate_xml_bundle`
/// (assetsbundle.py:436), applied by `xml()` at parse time (the parsed trees
/// of the port are function-local). Sets `xml:space="preserve"`, serializes
/// the element and escapes the characters that would break the javascript
/// template literal.
///
/// The serializer of `odoo_tools::xml_utils` declares the `xml` prefix
/// (`xmlns:xml="..."`) when an `xml:space` attribute is set, which lxml never
/// does (the `xml` prefix is predefined); the declaration is dropped, so the
/// template literals match the Python bundle bytes.
fn get_template(element: &XmlNode<'_>) -> OdooResult<String> {
    element.set("{http://www.w3.org/XML/1998/namespace}space", "preserve");
    let string = serialize::tostring(element)?;
    let string = string.replace(r#" xmlns:xml="http://www.w3.org/XML/1998/namespace""#, "");
    Ok(string
        .replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${"))
}

/// The classes of this unit file, for `models::all()`. `assetsbundle.py`
/// defines no `models.Model` class, so there is nothing to register.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    Vec::new()
}

#[cfg(test)]
#[path = "assetsbundle/test_support.rs"]
pub(crate) mod test_support;

#[cfg(test)]
mod tests {
    use super::*;

    use super::test_support;

    fn inline_js(url: &str, content: &str) -> Value {
        v!({"url": url, "filename": "", "content": content, "last_modified": -1.0})
    }

    fn inline_css(url: &str, content: &str) -> Value {
        v!({"url": url, "filename": "", "content": content, "last_modified": 1000.0})
    }

    /// `ANY_UNIQUE` is `'_' * 7` and `TRACKED_BUNDLES` the single tracked
    /// bundle of the Python module.
    #[test]
    fn constants() {
        assert_eq!(ANY_UNIQUE, "_______");
        assert_eq!(TRACKED_BUNDLES, ["web.assets_web"]);
        assert_eq!(EXTENSIONS, [".js", ".css", ".scss", ".sass", ".less", ".xml"]);
    }

    /// `is_css` (assetsbundle.py:198).
    #[test]
    fn is_css() {
        test_support::block_on(async {
        let env = test_support::env_with_ir_asset();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![inline_js("/a.js", "var a=1;")],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        assert!(bundle.is_css("css"));
        assert!(bundle.is_css("min.css"));
        assert!(bundle.is_css("css.map"));
        assert!(!bundle.is_css("js"));
        assert!(!bundle.is_css("min.js"));
        assert!(!bundle.is_css("%"));
        });
    }

    /// The `external_assets` filter of `__init__` (assetsbundle.py:71-75).
    #[test]
    fn external_assets_filtering() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![],
            vec![
                "http://test.external.link/style1.css".to_string(),
                "http://test.external.link/javascript1.js".to_string(),
                "http://test.external.link/font.woff".to_string(),
                "http://test.external.link/noext".to_string(),
            ],
            env,
            true,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        // the css and js urls stay, the fonts and the url without extension
        // are dropped (rpartition of a dotless url gives the whole url)
        assert_eq!(
            bundle.external_assets,
            ["http://test.external.link/style1.css", "http://test.external.link/javascript1.js"]
        );
        // css only
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![],
            vec![
                "http://test.external.link/style1.css".to_string(),
                "http://test.external.link/javascript1.js".to_string(),
            ],
            env,
            true,
            false,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        assert_eq!(bundle.external_assets, ["http://test.external.link/style1.css"]);
        });
    }

    /// `get_checksum`/`get_version` (assetsbundle.py:153, 150) on inline js
    /// assets -- the golden values computed with Python `hashlib.sha512` (see
    /// porting/tmp/probe_checksum.py).
    #[test]
    fn checksum_and_version_of_inline_js() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test_assetsbundle.bundle1".to_string(),
            vec![inline_js("/a.js", "var a=1;"), inline_js("/b.js", "var b=2;")],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        // unique_descriptor = f'{url or inline},{last_modified}' -- the url of
        // the file with last_modified -1 (rendered `-1.0` like Python)
        let checksum = bundle.get_checksum("js").await.unwrap();
        assert_eq!(
            checksum,
            "9ae59490a0020a03ac3f1e35fc68d175630a30cdcb29d95a5db427def4fb9c9a"
        );
        assert_eq!(bundle.get_version("js").await.unwrap(), "9ae5949");
        // the checksum is cached, like `self._checksum_cache`
        assert_eq!(bundle.get_checksum("js").await.unwrap(), checksum);
        // an unknown asset type raises ValueError → internal error
        let err = bundle.get_checksum("nope").await.unwrap_err();
        assert!(err.to_string().contains("Asset type nope not known"));
        });
    }

    /// The stylesheet `unique_descriptor` (assetsbundle.py:995) carries the
    /// direction and the autoprefix flag, so the rtl and ltr versions of a
    /// bundle get different versions (like `test_16_ltr_and_rtl_css_access`).
    #[test]
    fn css_checksum_depends_on_direction() {
        test_support::block_on(async {
        for (rtl, expected) in [
            (false, "14a4f9919978997370b70cafaa8e7f94a8c72f8738e258c778749c8b6dcdaef6"),
            (true, "4535de2908d635869d40eba6dda571ffc59f4344cb8f9b8c0ddf5cb31061027a"),
        ] {
            let env = test_support::detached_env();
            let bundle = AssetsBundle::new(
                "test_assetsbundle.bundle2".to_string(),
                vec![inline_css("/test.bundle/static/a.css", "body{color:red}")],
                vec![],
                env,
                true,
                false,
                false,
                false,
                rtl,
                None,
                false,
            )
            .await
            .unwrap();
            assert_eq!(bundle.get_checksum("css").await.unwrap(), expected);
            assert_eq!(
                bundle.get_version("css").await.unwrap(),
                &expected[..7]
            );
        }
        });
    }

    /// `get_asset_url` (assetsbundle.py:178): the bundle name carries the
    /// direction and the autoprefix flag, the url comes from
    /// `ir.asset._get_asset_bundle_url`.
    #[test]
    fn asset_url_composition() {
        test_support::block_on(async {
        let env = test_support::env_with_ir_asset();
        let bundle = AssetsBundle::new(
            "test_assetsbundle.bundle2".to_string(),
            vec![inline_css("/test.bundle/static/a.css", "body{color:red}")],
            vec![],
            env,
            true,
            false,
            false,
            false,
            true,
            None,
            true,
        )
        .await
        .unwrap();
        // f"{self.name}{direction}{autoprefixed}.{extension}"
        assert_eq!(
            bundle.get_asset_url(ANY_UNIQUE, "min.css", false).await.unwrap(),
            "/web/assets/_______/test_assetsbundle.bundle2.rtl.autoprefixed.min.css"
        );
        // js extensions get neither
        assert_eq!(
            bundle.get_asset_url(ANY_UNIQUE, "js", false).await.unwrap(),
            "/web/assets/_______/test_assetsbundle.bundle2.js"
        );
        // `min.css` and `css.map` are css, `css` is
        assert!(bundle.is_css("min.css"));
        });
    }

    /// `get_link` (assetsbundle.py:144) in debug and minified mode.
    #[test]
    fn link_in_debug_and_normal_mode() {
        test_support::block_on(async {
        let env = test_support::env_with_ir_asset();
        let bundle = AssetsBundle::new(
            "test_assetsbundle.bundle1".to_string(),
            vec![inline_js("/a.js", "var a=1;")],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        // non-debug: `min.js` with the bundle version
        assert_eq!(
            bundle.get_link("js").await.unwrap(),
            "/web/assets/a73628c/test_assetsbundle.bundle1.min.js"
        );
        // debug: `js` without a version (is_debug_assets)
        let env = test_support::env_with_ir_asset();
        let bundle = AssetsBundle::new(
            "test_assetsbundle.bundle1".to_string(),
            vec![inline_js("/a.js", "var a=1;")],
            vec![],
            env,
            false,
            true,
            false,
            true,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        assert_eq!(
            bundle.get_link("js").await.unwrap(),
            "/web/assets/debug/test_assetsbundle.bundle1.js"
        );
        });
    }

    /// `get_links` (assetsbundle.py:125): the external assets come first, then
    /// the css and js links; a binary bundle has one link per binary.
    #[test]
    fn links() {
        test_support::block_on(async {
        // css + js bundle
        let env = test_support::env_with_ir_asset();
        let bundle = AssetsBundle::new(
            "test_assetsbundle.bundle4".to_string(),
            vec![
                inline_css("/test.bundle/static/a.css", "body{color:red}"),
                inline_js("/test.bundle/static/a.js", "var a=1;"),
            ],
            vec![
                "http://test.external.link/style1.css".to_string(),
                "http://test.external.link/javascript1.js".to_string(),
            ],
            env,
            true,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let links = bundle.get_links().await.unwrap();
        // the external assets come first, then the css and the js links
        assert_eq!(links.len(), 4);
        assert_eq!(links[0], "http://test.external.link/style1.css");
        assert_eq!(links[1], "http://test.external.link/javascript1.js");
        // `/web/assets/{version}/{bundle_name}.{extension}`
        assert!(
            links[2].starts_with("/web/assets/")
                && links[2].ends_with("/test_assetsbundle.bundle4.min.css"),
            "{}",
            links[2]
        );
        assert!(
            links[3].starts_with("/web/assets/")
                && links[3].ends_with("/test_assetsbundle.bundle4.min.js"),
            "{}",
            links[3]
        );
        });
    }

    /// `get_links` of a binary bundle (assetsbundle.py:131): one link per
    /// binary.
    #[test]
    fn binary_bundle_links() {
        test_support::block_on(async {
        let env = test_support::env_with_ir_asset();
        let bundle = AssetsBundle::new(
            "test_assetsbundle.bundle5".to_string(),
            vec![v!({
                "url": "/test.bundle/static/font.woff",
                "filename": "test.bundle/static/font.woff",
                "content": "",
                "last_modified": -1.0,
                "definition_bundle": "test_assetsbundle.bundle5",
            })],
            vec![],
            env,
            false,
            false,
            true,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        assert_eq!(bundle.binaries.len(), 1);
        assert_eq!(bundle.binaries[0].extension, "woff");
        assert_eq!(bundle.binaries[0].definition_bundle, "test_assetsbundle.bundle5");
        let links = bundle.get_links().await.unwrap();
        assert_eq!(links.len(), 1);
        // `get_link` of a binary bundle is never the debug form (`use_debug`
        // is false when `has_binary`): the extension is always `min.{ext}`
        assert!(links[0].ends_with("/test_assetsbundle.bundle5.min.woff"), "{}", links[0]);
        });
    }

    /// The warning of `__init__` for a binary bundle without binaries
    /// (assetsbundle.py:122) -- and the file dispatch of the constructor.
    #[test]
    fn binary_bundle_without_binary_file_warns() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        // a js file only: the bundle stays empty of binaries
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![inline_js("/test.bundle/static/a.js", "var a=1;")],
            vec![],
            env,
            false,
            true,
            true,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        assert!(bundle.binaries.is_empty());
        assert_eq!(bundle.javascripts.len(), 1);
        });
    }

    /// `preprocess_css` (assetsbundle.py:611) with plain css assets: the
    /// assets are minified and joined. The header name is the base
    /// `name` property -- `'<inline asset>'` when the asset has an inline
    /// content, url or not.
    #[test]
    fn preprocess_css_plain_assets() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let mut bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![
                inline_css("/test.bundle/static/a.css", "body {\n  color: red;\n}"),
                inline_css("/test.bundle/static/b.css", ".c { color: blue; }"),
            ],
            vec![],
            env,
            true,
            false,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let css = bundle.preprocess_css(false, None).await.unwrap();
        assert_eq!(
            css,
            "\n/* <inline asset> */\nbody{color: red;}\n\n/* <inline asset> */\n.c{color: blue;}"
        );
        });
    }

    /// `run_rtlcss` (assetsbundle.py:694) -- without an addons path configured,
    /// `file_path("base/data/rtlcss.json")` fails (the Python `file_path`
    /// raises as well).
    #[test]
    fn run_rtlcss_without_addons_path() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![],
            vec![],
            env,
            true,
            false,
            false,
            false,
            true,
            None,
            false,
        )
        .await
        .unwrap();
        // the global `odoo::config` of the test process has no addons path
        assert!(bundle.run_rtlcss("body{color:red}").is_err());
        });
    }

    /// `compile_css` (assetsbundle.py:651): the @import sanitization keeps the
    /// module imports once (their reference has no `.`), records the forbidden
    /// ones in `css_errors` and forwards the sanitized source to the compiler.
    #[test]
    fn compile_css_sanitizes_imports() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![],
            vec![],
            env,
            true,
            false,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let source = "@import \"bootstrap\";\n@import \"bootstrap\";\n@import \"./local.scss\";\n@import \"/abs.scss\";\n@import \"~/tilde.scss\";\n@import \"other\";\nbody{color:red}";
        let compiled = bundle
            .compile_css(&|source| Ok(source.to_string()), source)
            .unwrap();
        // the kept imports are deduplicated; the local ones are removed
        assert_eq!(
            compiled,
            "@import \"bootstrap\";\n\n\n\n\n@import \"other\";\nbody{color:red}"
        );
        let errors = bundle.css_errors();
        assert_eq!(errors.len(), 4, "{errors:?}");
        assert!(errors[0].contains("Local import 'bootstrap' is forbidden"), "{errors:?}");
        assert!(errors[1].contains("Local import './local.scss' is forbidden"), "{errors:?}");
        assert!(errors[2].contains("Local import '/abs.scss' is forbidden"), "{errors:?}");
        assert!(errors[3].contains("Local import '~/tilde.scss' is forbidden"), "{errors:?}");
        });
    }

    /// The compile errors go through `get_preprocessor_error` (assetsbundle.py:733).
    #[test]
    fn compile_css_error_message() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![],
            vec![],
            env,
            true,
            false,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let compiled = bundle
            .compile_css(
                &|_source| Err(PipelineError::Compile("Error: Invalid CSS after ...".to_string())),
                "body{color:red}",
            )
            .unwrap();
        assert_eq!(compiled, "");
        let errors = bundle.css_errors();
        assert_eq!(errors.len(), 1);
        assert_eq!(
            errors[0],
            "Error: Invalid CSS after ...This error occurred while compiling the bundle 'test.bundle' containing:"
        );
        });
    }

    /// `get_preprocessor_error` (assetsbundle.py:733) lists the preprocessed
    /// stylesheets of the bundle.
    #[test]
    fn preprocessor_error_lists_stylesheets() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let mut bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![
                inline_css("/test.bundle/static/a.scss", ".rule1\n  color: red"),
                inline_css("/test.bundle/static/b.css", "body{}"),
            ],
            vec![],
            env,
            true,
            false,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let error = bundle.get_preprocessor_error("Error: something bad\nLoad paths: [x]", None);
        assert_eq!(
            error,
            "Error: something bad\nThis error occurred while compiling the bundle 'test.bundle' containing:\n    - /test.bundle/static/a.scss"
        );
        // an inline preprocessed stylesheet is reported as `<inline sass>`;
        // the plain stylesheets and the inline at-rules asset (a plain
        // `StylesheetAsset(self, inline=at_rules)`) are not listed
        bundle.stylesheets.insert(
            0,
            StylesheetAsset::new(
                bundle.shared.clone(),
                StylesheetKind::Sass,
                Some(".at-rule{}".to_string()),
                None,
                None,
                None,
                false,
                false,
                Object::new(),
            )
            .unwrap(),
        );
        bundle
            .stylesheets
            .push(StylesheetAsset::new_inline(bundle.shared.clone(), "body{}".to_string()).unwrap());
        let error = bundle.get_preprocessor_error("", None);
        assert!(error.ends_with("\n    - <inline sass>\n    - /test.bundle/static/a.scss"), "{error}");
        });
    }

    /// `get_rtlcss_error` (assetsbundle.py:745).
    #[test]
    fn rtlcss_error_message() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![],
            vec![],
            env,
            true,
            false,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        assert_eq!(
            bundle.get_rtlcss_error("Error: bad css\n  Use --trace for backtrace.", Some("x")),
            "Error: bad css\nThis error occurred while compiling the bundle 'test.bundle' containing:"
        );
        });
    }

    /// `autoprefix_css` (assetsbundle.py:678) -- golden outputs computed with
    /// the Python source (porting/tmp/probe_fixes.py): the source is stripped
    /// first, so the samples embed the declarations in a rule (a declaration
    /// needs a preceding space or tab to be prefixed).
    #[test]
    fn autoprefix_css_matches_python() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![],
            vec![],
            env,
            true,
            false,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let cases = [
            (
                "b{ appearance: none;}",
                "b{-webkit-appearance: none; -moz-appearance: none; appearance: none;}",
            ),
            ("b{ display: flex;}", "b{display: -webkit-box; display: -webkit-flex; display: flex;}"),
            (
                "b{ display: inline-flex;}",
                "b{display: -webkit-inline-box; display: -webkit-inline-flex; display: inline-flex;}",
            ),
            ("b{ justify-content: flex-start;}", "b{-webkit-box-pack: start; justify-content: flex-start;}"),
            ("b{ flex-flow: row nowrap;}", "b{-webkit-flex-flow: row nowrap; flex-flow: row nowrap;}"),
            (
                "b{ flex-direction: column;}",
                "b{-webkit-box-orient: vertical; -webkit-box-direction: normal; -webkit-flex-direction: column; flex-direction: column;}",
            ),
            ("b{ flex-wrap: wrap;}", "b{-webkit-flex-wrap: wrap; flex-wrap: wrap;}"),
            (
                "b{ flex: 1 1 100;}",
                "b{-webkit-box-flex: 1; -webkit-flex: 1 1 100; flex: 1 1 100;}",
            ),
            (
                "b{ flex: 0 0 auto;}",
                "b{-webkit-box-flex: 0; -webkit-flex: 0 0 auto; flex: 0 0 auto;}",
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(bundle.autoprefix_css(source), expected, "of {source:?}");
        }
        // the css variables are not prefixed (`--dummy-display: flex;`)
        assert_eq!(
            bundle.autoprefix_css("b{ --dummy-display: flex;}"),
            "b{ --dummy-display: flex;}"
        );
        // an unprefixed declaration with no space before it stays untouched
        assert_eq!(bundle.autoprefix_css("appearance: none;"), "appearance: none;");
        });
    }

    /// `split_with_captures` reproduces Python's `re.split` with groups (the
    /// fragments of `preprocess_css`, assetsbundle.py:639).
    #[test]
    fn split_with_captures_like_python() {
        // Python: re.split(r"/\*! ([a-f0-9-]+) \*/", "a/*! a1b2 */b/*! c3d4 */c")
        //        → ['a', 'a1b2', 'b', 'c3d4', 'c']
        assert_eq!(
            split_with_captures(&RX_CSS_SPLIT, "a/*! a1b2 */b/*! c3d4 */c"),
            ["a", "a1b2", "b", "c3d4", "c"]
        );
        // no marker → the whole text
        assert_eq!(split_with_captures(&RX_CSS_SPLIT, "plain css"), ["plain css"]);
    }

    /// `xml` (assetsbundle.py:469) on a bundle of inline templates.
    #[test]
    fn xml_blocks() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![
                v!({"url": "/test.bundle/static/a.xml", "filename": "", "content": "<odoo><t t-name=\"first\">hello</t></odoo>", "last_modified": -1.0}),
                v!({"url": "/test.bundle/static/b.xml", "filename": "", "content": "<odoo><t t-name=\"second\" t-inherit=\"first\" t-inherit-mode=\"extension\"/></odoo>", "last_modified": -1.0}),
            ],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        assert_eq!(bundle.templates.len(), 2);
        let blocks = bundle.xml().await.unwrap();
        assert_eq!(blocks.len(), 2);
        match &blocks[0] {
            XmlBlock::Templates(templates) => {
                assert_eq!(templates.len(), 1);
                assert_eq!(templates[0].name, "first");
                assert_eq!(templates[0].inherit_from, None);
                assert!(templates[0].template.contains("xml:space=\"preserve\""), "{}", templates[0].template);
                assert!(templates[0].template.contains("t-name=\"first\""), "{}", templates[0].template);
                assert!(templates[0].template.contains("hello"), "{}", templates[0].template);
            }
            other => panic!("expected a templates block, got {other:?}"),
        }
        match &blocks[1] {
            XmlBlock::Extensions(extensions) => {
                assert_eq!(extensions.len(), 1);
                assert_eq!(extensions[0].0, "first");
                assert_eq!(extensions[0].1.len(), 1);
            }
            other => panic!("expected an extensions block, got {other:?}"),
        }
        });
    }

    /// `generate_xml_bundle` (assetsbundle.py:428) builds the javascript
    /// template registration.
    #[test]
    fn generate_xml_bundle() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![
                v!({"url": "/test.bundle/static/a.xml", "filename": "", "content": "<odoo><t t-name=\"first\">hello</t></odoo>", "last_modified": -1.0}),
                v!({"url": "/test.bundle/static/b.xml", "filename": "", "content": "<odoo><t t-name=\"second\" t-inherit=\"first\" t-inherit-mode=\"extension\">world</t></odoo>", "last_modified": -1.0}),
            ],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let js = bundle.generate_xml_bundle().await.unwrap();
        assert!(
            js.starts_with("registerTemplate(\"first\", `/test.bundle/static/a.xml`, `"),
            "{js}"
        );
        // the template literal is escaped and the parents are all defined
        // (`xml:space` without the xmlns declaration, like lxml; the attribute
        // order of the extension element is the serializer's -- lxml would
        // keep the document order of `t-name="second"` first)
        assert!(js.contains("<t t-name=\"first\" xml:space=\"preserve\">hello</t>"), "{js}");
        assert!(
            js.contains("registerTemplateExtension(\"first\", `/test.bundle/static/b.xml`, `<t t-inherit=\"first\" t-inherit-mode=\"extension\" t-name=\"second\" xml:space=\"preserve\">world</t>`)"),
            "{js}"
        );
        assert!(!js.contains("checkPrimaryTemplateParents"), "{js}");
        assert!(!js.contains("console.error"), "{js}");
        });
    }

    /// `generate_xml_bundle` reports the missing parents
    /// (assetsbundle.py:460-465).
    #[test]
    fn generate_xml_bundle_missing_parents() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![
                v!({"url": "/test.bundle/static/a.xml", "filename": "", "content": "<odoo><t t-name=\"child\" t-inherit=\"missing-parent\" t-inherit-mode=\"primary\"/></odoo>", "last_modified": -1.0}),
            ],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let js = bundle.generate_xml_bundle().await.unwrap();
        assert!(js.contains("checkPrimaryTemplateParents([\"missing-parent\"]);"), "{js}");
        });
    }

    /// `xml` raises `XMLAssetError` for the broken templates
    /// (`test_01_broken_xml`, `test_04_template_wo_name`), with the message of
    /// the Python source.
    #[test]
    fn xml_errors() {
        test_support::block_on(async {
        // a broken file → `Could not parse file: ...`
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test_assetsbundle.broken_xml".to_string(),
            vec![v!({
                "url": "/test_assetsbundle/static/invalid_src/xml/invalid_xml.xml",
                "filename": "",
                "content": "<odoo><t t-name=\"SomeComponent\">\n        <div>\n    </t></odoo>",
                "last_modified": -1.0,
            })],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let error = bundle.xml().await.unwrap_err();
        assert!(matches!(error, PipelineError::XmlAsset(_)), "{error:?}");
        let message = error.message();
        assert!(message.starts_with("'Could not parse file: "), "{message}");
        assert!(message.contains("in file '/test_assetsbundle/static/invalid_src/xml/invalid_xml.xml'"), "{message}");

        // a template without a t-name → "Template name is missing."
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test_assetsbundle.wo_name".to_string(),
            vec![v!({
                "url": "/test_assetsbundle/static/invalid_src/xml/template_wo_name.xml",
                "filename": "",
                "content": "<odoo><t/></odoo>",
                "last_modified": -1.0,
            })],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let error = bundle.xml().await.unwrap_err();
        assert_eq!(
            error.message(),
            "'Template name is missing.' in file '/test_assetsbundle/static/invalid_src/xml/template_wo_name.xml'"
        );

        // an invalid inherit mode
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![v!({
                "url": "/test_assetsbundle/static/x.xml",
                "filename": "",
                "content": "<odoo><t t-inherit=\"other\" t-inherit-mode=\"wrong\"/></odoo>",
                "last_modified": -1.0,
            })],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let error = bundle.xml().await.unwrap_err();
        assert!(error.message().contains("Invalid inherit mode. Module \"test_assetsbundle\" and template name \"None\""), "{error}");

        // a file in error (`test_05_file_not_found`): the missing file gives
        // the asset no filename (`_get_paths` returns `(path, None, None)`),
        // so `stat` raises AssetNotFound, which `_fetch_content` turns into
        // `AssetError('Could not get content for ...')` and the XML asset
        // re-raises as XMLAssetError
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![v!({
                "url": "/test_assetsbundle/static/invalid_src/xml/file_not_found.xml",
                "filename": "",
                "content": "",
                "last_modified": -1.0,
            })],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let error = bundle.xml().await.unwrap_err();
        assert!(
            error.message().contains("Could not get content for /test_assetsbundle/static/invalid_src/xml/file_not_found.xml."),
            "{error}"
        );
        });
    }

    /// `generate_xml_bundle` turns the XMLAssetError of `xml()` into a
    /// javascript `throw new Error(...)` (assetsbundle.py:433-434).
    #[test]
    fn generate_xml_bundle_catches_xml_error() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test_assetsbundle.broken_xml".to_string(),
            vec![v!({
                "url": "/test_assetsbundle/static/invalid_src/xml/invalid_xml.xml",
                "filename": "",
                "content": "<odoo><t t-name=\"SomeComponent\">\n<div>\n</t></odoo>",
                "last_modified": -1.0,
            })],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let js = bundle.generate_xml_bundle().await.unwrap();
        assert!(js.starts_with("throw new Error("), "{js}");
        assert!(js.contains("Could not parse file: "), "{js}");
        });
    }

    /// `js` and `css` return the saved attachment; here only the
    /// template-bundle shaping is exercised (the minified path needs `rjsmin`,
    /// the saving needs the database -- see the status file).
    #[test]
    fn template_bundle_shape() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = AssetsBundle::new(
            "test.bundle".to_string(),
            vec![v!({
                "url": "/test.bundle/static/a.xml",
                "filename": "",
                "content": "<odoo><t t-name=\"first\">hello</t></odoo>",
                "last_modified": -1.0,
            })],
            vec![],
            env,
            false,
            true,
            false,
            false,
            false,
            None,
            false,
        )
        .await
        .unwrap();
        let templates = bundle.generate_xml_bundle().await.unwrap();
        // the literal of `js` (assetsbundle.py:362-374), after dedent
        let template_bundle = textwrap_dedent(&format!(
            r#"

            /*******************************************
            *  Templates                               *
            *******************************************

            odoo.define("{name}.bundle.xml", ["@web/core/templates"], function(require) {{
                "use strict";
                const {{ checkPrimaryTemplateParents, registerTemplate, registerTemplateExtension }} = require("@web/core/templates");
                /* {name} */
                {templates}
            }});
        "#,
            name = bundle.name(),
            templates = templates,
        ));
        assert_eq!(
            template_bundle,
            format!(
                "\n\n/*******************************************\n*  Templates                               *\n*******************************************\n\nodoo.define(\"test.bundle.bundle.xml\", [\"@web/core/templates\"], function(require) {{\n    \"use strict\";\n    const {{ checkPrimaryTemplateParents, registerTemplate, registerTemplateExtension }} = require(\"@web/core/templates\");\n    /* test.bundle */\n    {templates}\n}});\n"
            )
        );
        });
    }

    /// `textwrap_dedent` -- the behaviors of the Python stdlib function.
    #[test]
    fn dedent_matches_python() {
        // the common margin is removed
        assert_eq!(textwrap_dedent("    a\n      b\n    c"), "a\n  b\nc");
        // whitespace-only lines do not shrink the margin
        assert_eq!(textwrap_dedent("  a\n\n    b\n"), "a\n\n  b\n");
        // a tab and space mix takes the common prefix
        assert_eq!(textwrap_dedent("\ta\n\tb"), "a\nb");
        // nothing to remove
        assert_eq!(textwrap_dedent("a\nb"), "a\nb");
        // the margin of the deeper lines is kept
        assert_eq!(textwrap_dedent("      a\n        b"), "a\n  b");
    }

    /// `uuid4_str` -- the shape and the uniqueness of the asset ids.
    #[test]
    fn uuid4_shape_and_uniqueness() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..10_000 {
            let id = uuid4_str();
            assert_eq!(id.len(), 36);
            let groups: Vec<&str> = id.split('-').collect();
            assert_eq!(groups.iter().map(|g| g.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
            assert!(id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
            // version 4 and variant bits, like a real uuid4
            assert!(groups[2].starts_with('4'));
            assert!(matches!(groups[3].chars().next().unwrap(), '8' | '9' | 'a' | 'b'));
            assert!(seen.insert(id), "duplicate uuid4");
        }
    }

    /// `source_root_of` -- the source root of the sourcemap generators
    /// (assetsbundle.py:394-398), computed with the Python expression.
    #[test]
    fn sourcemap_source_root() {
        assert_eq!(source_root_of("/web/assets/abc/bundle.min.js"), "../../../");
        assert_eq!(source_root_of("/web/assets/abc/x/y.min.js"), "../../../../");
        assert_eq!(source_root_of("/web/assets/debug/test.bundle.css"), "../../../");
        assert_eq!(source_root_of("/short"), "/");
    }

    /// `defs()` stays empty: the Python file has no model class.
    #[test]
    fn defs_is_empty() {
        assert!(defs().is_empty());
    }
}
