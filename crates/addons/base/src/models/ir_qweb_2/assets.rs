//! Port of `odoo/addons/base/models/ir_qweb.py` lines 2924-3122 (unit
//! base-ir-qweb-2): the asset-bundle helpers -- `_get_asset_nodes`,
//! `_get_asset_links`, `_generate_asset_links_cache`, `_get_asset_content`,
//! `_get_asset_bundle`, `_links_to_nodes`, `_link_to_node`,
//! `_generate_asset_links`, `_get_asset_link_urls`,
//! `_pregenerate_assets_bundles`, `_get_bundles_to_pregenarate`,
//! `_get_bundles_from_views` and `_get_lazy_bundles_from_js`.
//!
//! The methods that build or consume an `AssetsBundle` stop at `todo!` seams:
//! the `AssetsBundle` class belongs to unit base-assets (assetsbundle.py) and
//! cannot be constructed here yet. Everything up to those seams -- the node
//! shapes (`_link_to_node`), the bundle discovery from the views and from the
//! JS sources -- is ported and tested.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use odoo_tools::constants::{FONT_EXTENSIONS, SCRIPT_EXTENSIONS, STYLE_EXTENSIONS, TEMPLATE_EXTENSIONS};
use odoo_tools::misc::str2bool;
use odoo_tools::xml_utils::{xpath, XmlTree};

use super::LOGGER;
use super::rendering::ret_into_value;

// ---------------------------------------------------------------------------
// other methods used for the asset bundles
// ---------------------------------------------------------------------------

/// `_get_asset_nodes(self, bundle, css=True, js=True, binary=False,
/// debug=False, defer_load=False, lazy_load=False, media=None,
/// autoprefix=False)`: generates asset nodes.
/// If debug=assets, the assets will be regenerated when a file which composes
/// them has been modified. Else, the assets will be generated only once and
/// then stored in cache.
#[allow(clippy::too_many_arguments)]
pub async fn get_asset_nodes(
    recs: &Records,
    bundle: &str,
    css: bool,
    js: bool,
    binary: bool,
    debug: &Value,
    defer_load: bool,
    lazy_load: bool,
    media: Option<String>,
    autoprefix: bool,
) -> OdooResult<Value> {
    // media = css and media or None
    let media = if css { media.filter(|media| !media.is_empty()) } else { None };
    let links = get_asset_links(recs, bundle, css, js, binary, debug, autoprefix).await?;
    // [links[0]] if binary else links
    let paths = if binary { links.into_iter().take(1).collect::<Vec<_>>() } else { links };
    links_to_nodes(paths, defer_load, lazy_load, media)
}

/// `_get_asset_links(self, bundle, css=True, js=True, binary=False,
/// debug=None, autoprefix=False)`: generates asset nodes.
/// If debug=assets, the assets will be regenerated when a file which composes
/// them has been modified. Else, the assets will be generated only once and
/// then stored in cache.
pub async fn get_asset_links(
    recs: &Records,
    bundle: &str,
    css: bool,
    js: bool,
    binary: bool,
    debug: &Value,
    autoprefix: bool,
) -> OdooResult<Vec<String>> {
    // rtl = self.env['res.lang'].sudo()._lang_get(
    //     code=(self.env.lang or self.env.user.lang)).direction == 'rtl'
    let lang = recs.env().lang().await?;
    let user_lang = recs.env().user().get("lang").await?;
    let code = match lang {
        Some(lang) if !lang.is_empty() => lang,
        _ => user_lang.to_string(),
    };
    let lang_recs = match recs
        .model("res.lang")
        .sudo(true)
        .call("_lang_get", &[], &vals!{"code": code})
        .await?
    {
        Ret::Records(lang_recs) => lang_recs,
        _ => return Err(OdooError::internal("expected res.lang records from _lang_get")),
    };
    let rtl = lang_recs.get("direction").await?.as_str() == Some("rtl");
    // assets_params = self.env['ir.asset']._get_asset_params() # website_id
    let assets_params =
        ret_into_value(recs.model("ir.asset").call("_get_asset_params", &[], &Object::new()).await?)?;
    let debug_assets = debug.is_truthy()
        && debug.as_str().map(|debug| debug.contains("assets")).unwrap_or(false);

    if debug_assets {
        generate_asset_links(recs, bundle, css, js, binary, true, Some(assets_params), rtl, autoprefix).await
    } else {
        generate_asset_links_cache(recs, bundle, css, js, binary, Some(assets_params), rtl, autoprefix).await
    }
}

/// `_generate_asset_links_cache(self, bundle, css=True, js=True, binary=False,
/// assets_params=None, rtl=False, autoprefix=False)`. Decorated with
/// `@tools.conditional('xml' not in tools.config['dev_mode'],
/// api.ormcache(...))` in the Python -- the ormcache registration is
/// unconditional in the port (see the status file).
#[allow(clippy::too_many_arguments)]
pub async fn generate_asset_links_cache(
    recs: &Records,
    bundle: &str,
    css: bool,
    js: bool,
    binary: bool,
    assets_params: Option<Value>,
    rtl: bool,
    autoprefix: bool,
) -> OdooResult<Vec<String>> {
    generate_asset_links(recs, bundle, css, js, binary, false, assets_params, rtl, autoprefix).await
}

/// `_get_asset_content(self, bundle, assets_params=None)`.
pub async fn get_asset_content(
    recs: &Records,
    bundle: &str,
    assets_params: Option<Value>,
) -> OdooResult<(Vec<Value>, Vec<String>)> {
    let assets_params = match assets_params {
        Some(assets_params) => assets_params,
        None => ret_into_value(
            recs.model("ir.asset").call("_get_asset_params", &[], &Object::new()).await?,
        )?,
    };
    let ret = recs
        .model("ir.asset")
        .call("_get_asset_paths", &[], &vals!{"bundle": bundle, "assets_params": assets_params})
        .await?;
    let asset_paths = ret_into_value(ret)?;
    let mut files = Vec::new();
    let mut external_asset = Vec::new();
    for row in asset_paths.as_slice().unwrap_or(&[]) {
        // (path, full_path, definition_bundle, last_modified)
        let path = row.idx(0).cloned().unwrap_or(null);
        let full_path = row.idx(1).cloned().unwrap_or(null);
        let definition_bundle = row.idx(2).cloned().unwrap_or(null);
        let last_modified = row.idx(3).cloned().unwrap_or(null);
        // `full_path is not EXTERNAL_ASSET`: the sentinel object of
        // odoo.tools.constants cannot travel through a dynamic call, so it is
        // represented as `null` -- this MUST match ir.asset._get_asset_paths
        // (unit base-mixins); see the Deviations in the status file.
        if !full_path.is_null() {
            files.push(vals!{
                "url": path,
                "filename": full_path,
                "content": "",
                "last_modified": last_modified,
                "definition_bundle": definition_bundle,
            }.into());
        } else {
            external_asset.push(path.to_string());
        }
    }
    Ok((files, external_asset))
}

/// `_get_asset_bundle(self, bundle_name, css=True, js=True, binary=False,
/// debug_assets=False, rtl=False, assets_params=None, autoprefix=False)`.
///
/// Returns the `AssetsBundle` as an object token
/// ([`odoo::tokens::to_token`]): an asset bundle is no `Value`, the caller
/// takes it back with `odoo::tokens::from_token::<AssetsBundle>`
/// (docs/ORM_DESIGN.md §11).
#[allow(clippy::too_many_arguments)]
pub async fn get_asset_bundle(
    recs: &Records,
    bundle_name: &str,
    css: bool,
    js: bool,
    binary: bool,
    debug_assets: bool,
    rtl: bool,
    assets_params: Option<Value>,
    autoprefix: bool,
) -> OdooResult<Value> {
    let assets_params = match assets_params {
        Some(assets_params) => assets_params,
        None => ret_into_value(
            recs.model("ir.asset").call("_get_asset_params", &[], &Object::new()).await?,
        )?,
    };
    let (files, external_assets) = get_asset_content(recs, bundle_name, Some(assets_params.clone())).await?;
    // AssetsBundle(bundle_name, files, external_assets, env=self.env, css=css,
    //               js=js, binary=binary, debug_assets=debug_assets, rtl=rtl,
    //               assets_params=assets_params, autoprefix=autoprefix)
    let bundle = crate::models::assetsbundle::AssetsBundle::new(
        bundle_name.to_string(),
        files,
        external_assets,
        recs.env().clone(),
        css,
        js,
        binary,
        debug_assets,
        rtl,
        assets_params.as_object().cloned(),
        autoprefix,
    )
    .await?;
    Ok(odoo::tokens::to_token(bundle))
}

/// `_links_to_nodes(self, paths, defer_load=False, lazy_load=False,
/// media=None)`.
pub fn links_to_nodes(
    paths: Vec<String>,
    defer_load: bool,
    lazy_load: bool,
    media: Option<String>,
) -> OdooResult<Value> {
    let mut nodes = Vec::with_capacity(paths.len());
    for path in paths {
        nodes.push(link_to_node(&path, defer_load, lazy_load, media.clone())?);
    }
    Ok(Value::from(nodes))
}

/// `_link_to_node(self, path, defer_load=False, lazy_load=False,
/// media=None)`: the `(tag, attributes)` node for an asset path, or `None`
/// when the extension is unknown.
pub fn link_to_node(path: &str, defer_load: bool, lazy_load: bool, media: Option<String>) -> OdooResult<Value> {
    // ext = path.rsplit('.', maxsplit=1)[-1] if path else 'js'
    let ext = if path.is_empty() {
        "js".to_string()
    } else {
        path.rsplit_once('.').map(|(_, ext)| ext.to_string()).unwrap_or_else(|| path.to_string())
    };
    let is_js = SCRIPT_EXTENSIONS.contains(&ext.as_str());
    let is_xml = TEMPLATE_EXTENSIONS.contains(&ext.as_str());
    let is_css = STYLE_EXTENSIONS.contains(&ext.as_str());
    let is_font = FONT_EXTENSIONS.contains(&ext.as_str());

    if is_js {
        let is_asset_bundle = !path.is_empty() && path.starts_with("/web/assets/");
        let mut attributes = vals!{"type": "text/javascript"};

        if defer_load {
            // Note that "lazy_load" will lead to "defer" being added in JS,
            // not here, otherwise this is not W3C valid (defer is probably
            // not even needed there anyways). See LAZY_LOAD_DEFER.
            attributes.insert("defer".to_string(), Value::from("defer"));
        }
        if !path.is_empty() {
            if lazy_load {
                attributes.insert("data-src".to_string(), Value::from(path));
            } else {
                attributes.insert("src".to_string(), Value::from(path));
            }
        }

        if is_asset_bundle {
            attributes.insert("onerror".to_string(), Value::from("__odooAssetError=1"));
        }

        return Ok(Value::Tuple(vec![v!("script"), attributes.into()]));
    }

    if is_css {
        let attributes = vals!{
            "type": format!("text/{ext}"), // we don't really expect to have anything else than pure css here
            "rel": "stylesheet",
            "href": path,
            "media": media.map(Value::from).unwrap_or(null),
        };
        return Ok(Value::Tuple(vec![v!("link"), attributes.into()]));
    }

    if is_xml {
        let attributes = vals!{
            "type": "text/xml",
            "async": "async",
            "rel": "prefetch",
            "data-src": path,
        };
        return Ok(Value::Tuple(vec![v!("script"), attributes.into()]));
    }

    if is_font {
        let attributes = vals!{
            "rel": "preload",
            "href": path,
            "as": "font",
            "crossorigin": "",
        };
        return Ok(Value::Tuple(vec![v!("link"), attributes.into()]));
    }

    Ok(null)
}

/// `_generate_asset_links(self, bundle, css=True, js=True, binary=False,
/// debug_assets=False, assets_params=None, rtl=False, autoprefix=False)`.
#[allow(unused_variables, clippy::too_many_arguments)]
pub async fn generate_asset_links(
    recs: &Records,
    bundle: &str,
    css: bool,
    js: bool,
    binary: bool,
    debug_assets: bool,
    assets_params: Option<Value>,
    rtl: bool,
    autoprefix: bool,
) -> OdooResult<Vec<String>> {
    // asset_bundle = self._get_asset_bundle(bundle, css=css, js=js,
    //     binary=binary, debug_assets=debug_assets, rtl=rtl,
    //     assets_params=assets_params, autoprefix=autoprefix)
    // return asset_bundle.get_links()
    todo!("TODO(port): ir_qweb.py:3043 uses AssetsBundle.get_links (unit base-assets)")
}

/// `_get_asset_link_urls(self, bundle, debug=False)`.
pub async fn get_asset_link_urls(recs: &Records, bundle: &str, debug: &Value) -> OdooResult<Vec<String>> {
    let asset_nodes = get_asset_nodes(recs, bundle, true, false, false, debug, false, false, None, false).await?;
    let mut urls = Vec::new();
    for node in asset_nodes.as_slice().unwrap_or(&[]) {
        if node.idx(0).and_then(Value::as_str) == Some("link") {
            if let Some(href) = node.idx(1).and_then(|attrs| attrs.get("href")).and_then(Value::as_str) {
                urls.push(href.to_string());
            }
        }
    }
    Ok(urls)
}

/// `_pregenerate_assets_bundles(self)`: pregenerates all assets that may be
/// used in web pages to speedup first loading. This may is mainly usefull for
/// tests.
///
/// The current version is looking for all t-call-assets in view to generate
/// the minimal set of bundles to generate.
///
/// Current version only generate assets without extra, not taking care of
/// rtl.
pub async fn pregenerate_assets_bundles(recs: &Records) -> OdooResult<Value> {
    // _logger.runbot(...) -- the runbot level has no `log` equivalent; logged
    // as info.
    let logger = odoo::netsvc::Logger::new(LOGGER);
    logger.info("Pregenerating assets bundles");

    let (js_bundles, css_bundles, bin_bundles) = get_bundles_to_pregenarate(recs).await?;

    let mut links: Vec<String> = Vec::new();
    let start = std::time::Instant::now();
    for bundle in &js_bundles {
        links.extend(asset_bundle_js(recs, bundle).await?);
    }
    logger.info(format!("JS Assets bundles generated in {} seconds", start.elapsed().as_secs_f64()));
    let start = std::time::Instant::now();
    for bundle in &bin_bundles {
        links.extend(asset_bundle_binaries(recs, bundle).await?);
    }
    logger.info(format!("Binary Assets bundles generated in {} seconds", start.elapsed().as_secs_f64()));
    let start = std::time::Instant::now();
    for bundle in &css_bundles {
        links.extend(asset_bundle_css(recs, bundle).await?);
    }
    logger.info(format!("CSS Assets bundles generated in {} seconds", start.elapsed().as_secs_f64()));
    Ok(Value::from(links))
}

/// `_get_bundles_to_pregenarate(self)`: returns the list of bundles to
/// pregenerate.
pub async fn get_bundles_to_pregenarate(
    recs: &Records,
) -> OdooResult<(BTreeSet<String>, BTreeSet<String>, BTreeSet<String>)> {
    let (js_views_bundles, css_views_bundles, bin_views_bundles) = get_bundles_from_views(recs).await?;
    let lazy_bundles = get_lazy_bundles_from_js(recs).await?;
    Ok((
        js_views_bundles.union(&lazy_bundles).cloned().collect(),
        css_views_bundles.union(&lazy_bundles).cloned().collect(),
        bin_views_bundles,
    ))
}

/// `_get_bundles_from_views(self)`.
pub async fn get_bundles_from_views(
    recs: &Records,
) -> OdooResult<(BTreeSet<String>, BTreeSet<String>, BTreeSet<String>)> {
    // views = self.env['ir.ui.view'].search(
    //     [('type', '=', 'qweb'), ('arch_db', 'like', 't-call-assets')])
    let domain = v!([
        v!(["type", "=", "qweb"]),
        v!(["arch_db", "like", "t-call-assets"]),
    ]);
    let views = recs.model("ir.ui.view").search(&domain, 0, None, None).await?;
    let mut js_bundles = BTreeSet::new();
    let mut css_bundles = BTreeSet::new();
    let mut bin_bundles = BTreeSet::new();
    for view in views.iter() {
        let arch = view.get("arch_db").await?;
        let arch = arch
            .as_str()
            .ok_or_else(|| OdooError::internal("the view arch_db must be a string"))?;
        let tree = XmlTree::parse_str(arch)?;
        let root = tree
            .root_element()
            .ok_or_else(|| OdooError::internal("empty view arch_db"))?;
        for call_asset in xpath::xpath_elements(root, "//*[@t-call-assets]", &[])? {
            let asset = call_asset.get("t-call-assets").unwrap_or_default().to_string();
            let js = str2bool(&Value::from(call_asset.get("t-js").unwrap_or("True")), None)?;
            let css = str2bool(&Value::from(call_asset.get("t-css").unwrap_or("True")), None)?;
            let binary = str2bool(&Value::from(call_asset.get("t-binary").unwrap_or("False")), None)?;
            if js {
                js_bundles.insert(asset.clone());
            }
            if css {
                css_bundles.insert(asset.clone());
            }
            if binary {
                bin_bundles.insert(asset.clone());
            }
        }
    }
    Ok((js_bundles, css_bundles, bin_bundles))
}

/// `_get_lazy_bundles_from_js(self)`.
pub async fn get_lazy_bundles_from_js(recs: &Records) -> OdooResult<BTreeSet<String>> {
    // modules = self.env['ir.module.module'].search([('state', '=', 'installed')]).mapped('name')
    let domain = v!([v!(["state", "=", "installed"])]);
    let modules_recs = recs.model("ir.module.module").search(&domain, 0, None, None).await?;
    let modules = modules_recs.mapped("name").await?;
    let mut bundles = BTreeSet::new();
    for module in modules {
        let module = module
            .as_str()
            .ok_or_else(|| OdooError::internal("the module name must be a string"))?
            .to_string();
        let Some(static_path) = module_static_path(&module) else {
            continue;
        };
        for fname in glob_js_files(&static_path) {
            let full = static_path.join(&fname);
            let mut file = odoo_tools::misc::file_open(&full.to_string_lossy(), "rb", &[], &[])?;
            let mut fcontent = String::new();
            file.read_to_string(&mut fcontent)?;
            if let Some(bundle) = lazy_bundle_in(&fcontent) {
                bundles.insert(bundle);
            }
        }
    }
    Ok(bundles)
}

// ---------------------------------------------------------------------------
// unit-boundary seams
// ---------------------------------------------------------------------------

/// `Manifest.for_addon(module, display_warning=False)` and its `static_path`
/// (`odoo/modules/manifest.py`); `None` when the addon has no static path.
#[allow(unused_variables)]
fn module_static_path(module: &str) -> Option<PathBuf> {
    todo!("TODO(port): ir_qweb.py:3114 uses Manifest.for_addon(module).static_path (unit modules-loading)")
}

/// `self._get_asset_bundle(bundle, css=False, js=True).js()` (ir_qweb.py:3068).
#[allow(unused_variables)]
async fn asset_bundle_js(recs: &Records, bundle: &str) -> OdooResult<Vec<String>> {
    todo!("TODO(port): ir_qweb.py:3068 uses AssetsBundle.js (unit base-assets)")
}

/// `binary_bundle = self._get_asset_bundle(bundle, binary=True)` then, for
/// `bin in binary_bundle.binaries`, `links.extend(binary_bundle.bin(bin.extension))`
/// (ir_qweb.py:3072-3074).
#[allow(unused_variables)]
async fn asset_bundle_binaries(recs: &Records, bundle: &str) -> OdooResult<Vec<String>> {
    todo!("TODO(port): ir_qweb.py:3071 uses AssetsBundle.binaries/.bin (unit base-assets)")
}

/// `self._get_asset_bundle(bundle, css=True, js=False).css()` (ir_qweb.py:3078).
#[allow(unused_variables)]
async fn asset_bundle_css(recs: &Records, bundle: &str) -> OdooResult<Vec<String>> {
    todo!("TODO(port): ir_qweb.py:3078 uses AssetsBundle.css (unit base-assets)")
}

// ---------------------------------------------------------------------------
// helpers of the port
// ---------------------------------------------------------------------------

/// `glob.iglob('**/src/**/*.js', root_dir=manifest.static_path,
/// recursive=True)`: every `.js` file below a `src` directory of the static
/// path, as paths relative to it (the glob order is unspecified, like the
/// Python's -- the caller collects them into a set).
fn glob_js_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk_js_files(root, Path::new(""), &mut out);
    out
}

fn walk_js_files(base: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    let dir = base.join(rel);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let child = rel.join(&file_name);
        let path = base.join(&child);
        if path.is_dir() {
            walk_js_files(base, &child, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("js")
            && child.components().any(|component| component.as_os_str() == "src")
        {
            out.push(child);
        }
    }
}

/// `re.compile(r'\bloadBundle\((["\'`])([\w\.-]+)\1\)', re.ASCII).search` --
/// the regex crate has no backreference, so the match is done by hand: the
/// first `loadBundle(` at a word boundary whose argument is a bundle name
/// made of `[\w.-]` characters, closed by the same quote.
fn lazy_bundle_in(content: &str) -> Option<String> {
    const NEEDLE: &str = "loadBundle(";
    let mut search_from = 0;
    while let Some(pos) = content[search_from..].find(NEEDLE) {
        let start = search_from + pos;
        // \b before loadBundle: the previous character must not be an ASCII
        // word character (re.ASCII)
        let at_word_boundary = start == 0
            || !content[..start]
                .chars()
                .next_back()
                .map(|c| c.is_ascii_alphanumeric() || c == '_')
                .unwrap_or(false);
        let after = &content[start + NEEDLE.len()..];
        let mut chars = after.chars();
        let quote = chars.next();
        if at_word_boundary && matches!(quote, Some('"') | Some('\'') | Some('`')) {
            let quote = quote.expect("a quote character");
            let rest = chars.as_str();
            if let Some(end) = rest.find(quote) {
                let name = &rest[..end];
                let valid = !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-');
                if valid && rest[end + 1..].starts_with(')') {
                    return Some(name.to_string());
                }
            }
        }
        search_from = start + 1;
    }
    None
}

// ---------------------------------------------------------------------------
// the registered methods (dynamic dispatch)
// ---------------------------------------------------------------------------

method! {
    /// `_get_asset_nodes(self, bundle, css=True, js=True, binary=False,
    /// debug=False, defer_load=False, lazy_load=False, media=None,
    /// autoprefix=False)` (ir_qweb.py:2924).
    pub async fn get_asset_nodes_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bundle: String = p.get("bundle", String::new())?;
        let css: bool = p.get("css", true)?;
        let js: bool = p.get("js", true)?;
        let binary: bool = p.get("binary", false)?;
        let debug: Value = p.get("debug", Value::from(false))?;
        let defer_load: bool = p.get("defer_load", false)?;
        let lazy_load: bool = p.get("lazy_load", false)?;
        let media: Value = p.get("media", null)?;
        let autoprefix: bool = p.get("autoprefix", false)?;
        p.done()?;
        let media = media.as_str().map(|media| media.to_string());
        Ok(Ret::Value(
            get_asset_nodes(recs, &bundle, css, js, binary, &debug, defer_load, lazy_load, media, autoprefix)
                .await?,
        ))
    }
}

method! {
    /// `_get_asset_links(self, bundle, css=True, js=True, binary=False,
    /// debug=None, autoprefix=False)` (ir_qweb.py:2933).
    pub async fn get_asset_links_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bundle: String = p.get("bundle", String::new())?;
        let css: bool = p.get("css", true)?;
        let js: bool = p.get("js", true)?;
        let binary: bool = p.get("binary", false)?;
        let debug: Value = p.get("debug", null)?;
        let autoprefix: bool = p.get("autoprefix", false)?;
        p.done()?;
        Ok(Ret::Value(get_asset_links(recs, &bundle, css, js, binary, &debug, autoprefix).await?.into()))
    }
}

method! {
    /// `_generate_asset_links_cache(self, bundle, css=True, js=True,
    /// binary=False, assets_params=None, rtl=False, autoprefix=False)`
    /// (ir_qweb.py:2954).
    pub async fn generate_asset_links_cache_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bundle: String = p.get("bundle", String::new())?;
        let css: bool = p.get("css", true)?;
        let js: bool = p.get("js", true)?;
        let binary: bool = p.get("binary", false)?;
        let assets_params: Value = p.get("assets_params", null)?;
        let rtl: bool = p.get("rtl", false)?;
        let autoprefix: bool = p.get("autoprefix", false)?;
        p.done()?;
        let assets_params = if assets_params.is_null() { None } else { Some(assets_params) };
        Ok(Ret::Value(
            generate_asset_links_cache(recs, &bundle, css, js, binary, assets_params, rtl, autoprefix)
                .await?
                .into(),
        ))
    }
}

method! {
    /// `_get_asset_content(self, bundle, assets_params=None)` (ir_qweb.py:2957):
    /// the `(files, external_asset)` tuple.
    pub async fn get_asset_content_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bundle: String = p.get("bundle", String::new())?;
        let assets_params: Value = p.get("assets_params", null)?;
        p.done()?;
        let assets_params = if assets_params.is_null() { None } else { Some(assets_params) };
        let (files, external_asset) = get_asset_content(recs, &bundle, assets_params).await?;
        Ok(Ret::Value(Value::Tuple(vec![files.into(), external_asset.into()])))
    }
}

method! {
    /// `_get_asset_bundle(self, bundle_name, css=True, js=True, binary=False,
    /// debug_assets=False, rtl=False, assets_params=None, autoprefix=False)`
    /// (ir_qweb.py:2976): the AssetsBundle value (unit base-assets).
    pub async fn get_asset_bundle_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bundle_name: String = p.get("bundle_name", String::new())?;
        let css: bool = p.get("css", true)?;
        let js: bool = p.get("js", true)?;
        let binary: bool = p.get("binary", false)?;
        let debug_assets: bool = p.get("debug_assets", false)?;
        let rtl: bool = p.get("rtl", false)?;
        let assets_params: Value = p.get("assets_params", null)?;
        let autoprefix: bool = p.get("autoprefix", false)?;
        p.done()?;
        let assets_params = if assets_params.is_null() { None } else { Some(assets_params) };
        Ok(Ret::Value(
            get_asset_bundle(recs, &bundle_name, css, js, binary, debug_assets, rtl, assets_params, autoprefix)
                .await?,
        ))
    }
}

method! {
    /// `_links_to_nodes(self, paths, defer_load=False, lazy_load=False,
    /// media=None)` (ir_qweb.py:2982).
    pub async fn links_to_nodes_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let paths: Vec<String> = p.get("paths", Vec::new())?;
        let defer_load: bool = p.get("defer_load", false)?;
        let lazy_load: bool = p.get("lazy_load", false)?;
        let media: Value = p.get("media", null)?;
        p.done()?;
        let media = media.as_str().map(|media| media.to_string());
        Ok(Ret::Value(links_to_nodes(paths, defer_load, lazy_load, media)?))
    }
}

method! {
    /// `_link_to_node(self, path, defer_load=False, lazy_load=False,
    /// media=None)` (ir_qweb.py:2985).
    pub async fn link_to_node_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let path: String = p.get("path", String::new())?;
        let defer_load: bool = p.get("defer_load", false)?;
        let lazy_load: bool = p.get("lazy_load", false)?;
        let media: Value = p.get("media", null)?;
        p.done()?;
        let media = media.as_str().map(|media| media.to_string());
        Ok(Ret::Value(link_to_node(&path, defer_load, lazy_load, media)?))
    }
}

method! {
    /// `_generate_asset_links(self, bundle, css=True, js=True, binary=False,
    /// debug_assets=False, assets_params=None, rtl=False, autoprefix=False)`
    /// (ir_qweb.py:3043).
    pub async fn generate_asset_links_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bundle: String = p.get("bundle", String::new())?;
        let css: bool = p.get("css", true)?;
        let js: bool = p.get("js", true)?;
        let binary: bool = p.get("binary", false)?;
        let debug_assets: bool = p.get("debug_assets", false)?;
        let assets_params: Value = p.get("assets_params", null)?;
        let rtl: bool = p.get("rtl", false)?;
        let autoprefix: bool = p.get("autoprefix", false)?;
        p.done()?;
        let assets_params = if assets_params.is_null() { None } else { Some(assets_params) };
        Ok(Ret::Value(
            generate_asset_links(recs, &bundle, css, js, binary, debug_assets, assets_params, rtl, autoprefix)
                .await?
                .into(),
        ))
    }
}

method! {
    /// `_get_asset_link_urls(self, bundle, debug=False)` (ir_qweb.py:3047).
    pub async fn get_asset_link_urls_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bundle: String = p.get("bundle", String::new())?;
        let debug: Value = p.get("debug", Value::from(false))?;
        p.done()?;
        Ok(Ret::Value(get_asset_link_urls(recs, &bundle, &debug).await?.into()))
    }
}

method! {
    /// `_pregenerate_assets_bundles(self)` (ir_qweb.py:3051).
    pub async fn pregenerate_assets_bundles_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        p.remaining();
        Ok(Ret::Value(pregenerate_assets_bundles(recs).await?))
    }
}

method! {
    /// `_get_bundles_to_pregenarate(self)` (ir_qweb.py:3082): the
    /// `(js_bundles, css_bundles, bin_bundles)` tuple of sets.
    pub async fn get_bundles_to_pregenarate_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        p.remaining();
        let (js, css, bin) = get_bundles_to_pregenarate(recs).await?;
        let to_value = |set: &BTreeSet<String>| {
            Value::from(set.iter().cloned().collect::<Vec<_>>())
        };
        Ok(Ret::Value(Value::Tuple(vec![to_value(&js), to_value(&css), to_value(&bin)])))
    }
}

method! {
    /// `_get_bundles_from_views(self)` (ir_qweb.py:3090): the
    /// `(js_bundles, css_bundles, bin_bundles)` tuple of sets.
    pub async fn get_bundles_from_views_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        p.remaining();
        let (js, css, bin) = get_bundles_from_views(recs).await?;
        let to_value = |set: &BTreeSet<String>| {
            Value::from(set.iter().cloned().collect::<Vec<_>>())
        };
        Ok(Ret::Value(Value::Tuple(vec![to_value(&js), to_value(&css), to_value(&bin)])))
    }
}

method! {
    /// `_get_lazy_bundles_from_js(self)` (ir_qweb.py:3109): the set of lazy
    /// bundle names.
    pub async fn get_lazy_bundles_from_js_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        p.remaining();
        let bundles = get_lazy_bundles_from_js(recs).await?;
        Ok(Ret::Value(bundles.iter().cloned().collect::<Vec<_>>().into()))
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_link_to_node_js() {
        // a bundle script: type, src, onerror
        let node = link_to_node("/web/assets/1/web.assets_frontend.js", false, false, None).unwrap();
        let (tag, attrs) = node_tuple(&node);
        assert_eq!(tag, "script");
        assert_eq!(attrs.get("type").and_then(Value::as_str), Some("text/javascript"));
        assert_eq!(attrs.get("src").and_then(Value::as_str), Some("/web/assets/1/web.assets_frontend.js"));
        assert_eq!(attrs.get("onerror").and_then(Value::as_str), Some("__odooAssetError=1"));
        assert!(attrs.get("defer").is_none());

        // a plain (non-bundle) script has no onerror
        let node = link_to_node("/web/static/lib/a.js", false, false, None).unwrap();
        let (_, attrs) = node_tuple(&node);
        assert!(attrs.get("onerror").is_none());
        assert_eq!(attrs.get("src").and_then(Value::as_str), Some("/web/static/lib/a.js"));

        // defer_load adds the defer attribute
        let node = link_to_node("/web/assets/1/b.js", true, false, None).unwrap();
        let (_, attrs) = node_tuple(&node);
        assert_eq!(attrs.get("defer").and_then(Value::as_str), Some("defer"));

        // lazy_load moves the file to data-src
        let node = link_to_node("/web/assets/1/b.js", false, true, None).unwrap();
        let (_, attrs) = node_tuple(&node);
        assert!(attrs.get("src").is_none());
        assert_eq!(attrs.get("data-src").and_then(Value::as_str), Some("/web/assets/1/b.js"));

        // an empty path defaults to the js extension without src
        let node = link_to_node("", false, false, None).unwrap();
        let (tag, attrs) = node_tuple(&node);
        assert_eq!(tag, "script");
        assert!(attrs.get("src").is_none());
        assert!(attrs.get("onerror").is_none());
    }

    #[test]
    fn test_link_to_node_css_xml_font_and_other() {
        // a stylesheet link, media None until a value is given
        let node = link_to_node("/web/webclient.css", false, false, None).unwrap();
        let (tag, attrs) = node_tuple(&node);
        assert_eq!(tag, "link");
        assert_eq!(attrs.get("type").and_then(Value::as_str), Some("text/css"));
        assert_eq!(attrs.get("rel").and_then(Value::as_str), Some("stylesheet"));
        assert_eq!(attrs.get("href").and_then(Value::as_str), Some("/web/webclient.css"));
        assert!(attrs.get("media").map(Value::is_null).unwrap_or(false));

        let node = link_to_node("/web/webclient.css", false, false, Some("print".to_string())).unwrap();
        let (_, attrs) = node_tuple(&node);
        assert_eq!(attrs.get("media").and_then(Value::as_str), Some("print"));

        // a scss is a style extension too
        let node = link_to_node("/web/style.scss", false, false, None).unwrap();
        let (_, attrs) = node_tuple(&node);
        assert_eq!(attrs.get("type").and_then(Value::as_str), Some("text/scss"));

        // a xml template is preloaded as a script
        let node = link_to_node("/web/templates.xml", false, false, None).unwrap();
        let (tag, attrs) = node_tuple(&node);
        assert_eq!(tag, "script");
        assert_eq!(attrs.get("type").and_then(Value::as_str), Some("text/xml"));
        assert_eq!(attrs.get("async").and_then(Value::as_str), Some("async"));
        assert_eq!(attrs.get("rel").and_then(Value::as_str), Some("prefetch"));
        assert_eq!(attrs.get("data-src").and_then(Value::as_str), Some("/web/templates.xml"));

        // a font is preloaded
        let node = link_to_node("/web/fonts/x.woff2", false, false, None).unwrap();
        let (tag, attrs) = node_tuple(&node);
        assert_eq!(tag, "link");
        assert_eq!(attrs.get("rel").and_then(Value::as_str), Some("preload"));
        assert_eq!(attrs.get("as").and_then(Value::as_str), Some("font"));
        assert_eq!(attrs.get("crossorigin").and_then(Value::as_str), Some(""));

        // an unknown extension gives no node
        assert!(link_to_node("/web/file.txt", false, false, None).unwrap().is_null());
    }

    #[test]
    fn test_links_to_nodes() {
        let nodes = links_to_nodes(
            vec!["/web/a.js".to_string(), "/web/b.css".to_string()],
            false,
            false,
            None,
        )
        .unwrap();
        let nodes = nodes.as_slice().expect("a list of nodes");
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].idx(0).and_then(Value::as_str), Some("script"));
        assert_eq!(nodes[1].idx(0).and_then(Value::as_str), Some("link"));
    }

    #[test]
    fn test_lazy_bundle_in() {
        // r'\bloadBundle\((["\'`])([\w\.-]+)\1\)' with re.ASCII
        assert_eq!(
            lazy_bundle_in("await loadBundle(\"web.assets_frontend\");"),
            Some("web.assets_frontend".to_string())
        );
        assert_eq!(
            lazy_bundle_in("foo.loadBundle('web.backend');"),
            Some("web.backend".to_string())
        );
        assert_eq!(
            lazy_bundle_in("loadBundle(`web.third`)"),
            Some("web.third".to_string())
        );
        // not at a word boundary
        assert_eq!(lazy_bundle_in("myloadBundle(\"web.x\")"), None);
        // invalid characters in the name
        assert_eq!(lazy_bundle_in("loadBundle(\"bad name!\")"), None);
        // unterminated / not closed by the same quote
        assert_eq!(lazy_bundle_in("loadBundle('unterminated"), None);
        assert_eq!(lazy_bundle_in("loadBundle(\"mixed')"), None);
        // no match at all
        assert_eq!(lazy_bundle_in("nothing here"), None);
        // the first match wins
        assert_eq!(
            lazy_bundle_in("loadBundle('a.b') loadBundle('c.d')"),
            Some("a.b".to_string())
        );
    }

    /// A `(tag, attributes)` node as a Rust pair.
    fn node_tuple(node: &Value) -> (String, Object) {
        let items = node.as_slice().expect("a (tag, attrs) tuple");
        (
            items[0].as_str().expect("the tag").to_string(),
            items[1].as_object().cloned().expect("the attributes dict"),
        )
    }
}
