//! Port of the stylesheet classes of `odoo/addons/base/models/assetsbundle.py`
//! (unit base-assets): `StylesheetAsset`, `PreprocessedCSS` and its
//! subclasses `SassStylesheetAsset`, `ScssStylesheetAsset` and
//! `LessStylesheetAsset`.
//!
//! Python models them with a class tree; the port is one struct with a
//! [`StylesheetKind`], so the `isinstance(asset, PreprocessedCSS)` checks of
//! `AssetsBundle.preprocess_css` become kind comparisons and the per-class
//! overrides (`get_command`, `compile`, `minify`, `get_source`,
//! `unique_descriptor`) are `match` arms of the same methods.

use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};

use odoo::prelude::*;
use odoo_tools::misc::{file_path, find_in_path};
use regex::{Captures, Regex};

use super::web_assets::{AssetContent, WebAssetBase};
use super::{py_repr_str, BundleRef, PipelineError, PipelineResult};

/// The class tree of the stylesheet assets: `Plain` is `StylesheetAsset`
/// itself and the three others are the `PreprocessedCSS` subclasses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StylesheetKind {
    /// `StylesheetAsset`
    Plain,
    /// `SassStylesheetAsset`
    Sass,
    /// `ScssStylesheetAsset`
    Scss,
    /// `LessStylesheetAsset`
    Less,
}

impl StylesheetKind {
    /// `isinstance(asset, PreprocessedCSS)`.
    pub fn is_preprocessed(self) -> bool {
        !matches!(self, StylesheetKind::Plain)
    }
}

/// `ScssStylesheetAsset.precision` (assetsbundle.py:1114).
const SCSS_PRECISION: u32 = 8;

/// `ScssStylesheetAsset.output_style` (assetsbundle.py:1115).
const SCSS_OUTPUT_STYLE: &str = "expanded";

/// `SassStylesheetAsset.reindent` (assetsbundle.py:1076).
const SASS_REINDENT: &str = "    ";

/// The stylesheet kind of the file extension, as chosen by
/// `AssetsBundle.__init__` (assetsbundle.py:105-112).
pub(crate) fn kind_of_extension(extension: &str) -> StylesheetKind {
    match extension {
        "sass" => StylesheetKind::Sass,
        "scss" => StylesheetKind::Scss,
        "less" => StylesheetKind::Less,
        _ => StylesheetKind::Plain, // 'css'
    }
}

/// `StylesheetAsset.rx_full_url = re.compile(r"""\burl\(['"]?(.*?)['"]?\)""")`
/// (assetsbundle.py:979).
static RX_FULL_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\burl\(['\"]?(.*?)['\"]?\)"#).unwrap());

/// `StylesheetAsset.rx_import` without its negative lookahead (see
/// [`replace_imports`]) -- the pattern of assetsbundle.py:980.
static RX_IMPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"@import\s+(['\"])"#).unwrap());

/// `StylesheetAsset.rx_url` without its lookaround assertions (see
/// [`replace_urls`]) -- the pattern of assetsbundle.py:981.
static RX_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"url\s*\(\s*(['\"])?"#).unwrap());

/// `StylesheetAsset.rx_sourceMap = re.compile(r'(/\*# sourceMappingURL=.*)')`
/// (assetsbundle.py:982).
static RX_SOURCE_MAP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(/\*# sourceMappingURL=.*)").unwrap());

/// `StylesheetAsset.rx_charset = re.compile(r'(@charset "[^"]+";)')`
/// (assetsbundle.py:983).
static RX_CHARSET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(@charset "[^"]+";)"#).unwrap());

/// `SassStylesheetAsset.rx_indent = re.compile(r'^( +|\t+)', re.M)`
/// (assetsbundle.py:1074).
static RX_INDENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^( +|\t+)").unwrap());

/// The comment remover of `minify`
/// (`re.sub(r'/\*.*?\*/', '', content, flags=re.S)`).
static RX_CSS_COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)/\*.*?\*/").unwrap());

/// The whitespace cruncher of `minify` (`re.sub(r'\s+', ' ', content)`).
static RX_WHITESPACE_RUNS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// The brace tightener of `minify` (`re.sub(r' *([{}]) *', r'\1', content)`).
static RX_BRACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" *([{}]) *").unwrap());

/// `StylesheetAsset` and its `PreprocessedCSS` subclasses
/// (assetsbundle.py:978).
#[derive(Debug)]
pub struct StylesheetAsset {
    pub(crate) base: WebAssetBase,
    /// Which Python class this instance stands for.
    pub kind: StylesheetKind,
    /// `self.rtl`.
    pub rtl: bool,
    /// `self.autoprefix`.
    pub autoprefix: bool,
    /// `self.css_urls`: the bundle binary links to substitute in `url(...)`
    /// (Python's value may be `None`, i.e. falsy like an empty mapping here).
    pub css_urls: Object,
    /// `SassStylesheetAsset.indent`: the indentation found by `get_source`
    /// (kept for the lifetime of the asset, like the Python attribute).
    indent: Mutex<Option<String>>,
}

impl StylesheetAsset {
    /// `StylesheetAsset.__init__` (assetsbundle.py:985): `rtl`, `autoprefix`
    /// and `css_urls` default to `False`/`None` for the assets built without
    /// them (like the `at_rules` asset of `preprocess_css`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        bundle: BundleRef,
        kind: StylesheetKind,
        inline: Option<String>,
        url: Option<String>,
        filename: Option<String>,
        last_modified: Option<f64>,
        rtl: bool,
        autoprefix: bool,
        css_urls: Object,
    ) -> OdooResult<StylesheetAsset> {
        Ok(StylesheetAsset {
            base: WebAssetBase::new(bundle, inline, url, filename, last_modified)?,
            kind,
            rtl,
            autoprefix,
            css_urls,
            indent: Mutex::new(None),
        })
    }

    /// `StylesheetAsset(self, inline=at_rules)` of `preprocess_css`
    /// (assetsbundle.py:643): a plain asset without url.
    pub(crate) fn new_inline(bundle: BundleRef, inline: String) -> OdooResult<StylesheetAsset> {
        StylesheetAsset::new(
            bundle,
            StylesheetKind::Plain,
            Some(inline),
            None,
            None,
            None,
            false,
            false,
            Object::new(),
        )
    }

    /// the `name` cached property -- the base one (assetsbundle.py:794).
    pub fn name(&self) -> String {
        self.base.name()
    }

    /// the `id` cached property -- the base one (assetsbundle.py:785).
    pub fn id(&self) -> String {
        self.base.id()
    }

    /// the `bundle_version` property (assetsbundle.py:991). Python reaches the
    /// bundle through `self.bundle`; the port takes it as a parameter.
    pub async fn bundle_version(&self, bundle: &super::AssetsBundle) -> OdooResult<String> {
        bundle.get_version("css").await
    }

    /// the `unique_descriptor` cached property (assetsbundle.py:995): the
    /// direction and the autoprefix flag are part of the descriptor.
    pub async fn unique_descriptor(&self) -> PipelineResult<String> {
        if let Some(cached) = self.base.unique_descriptor_cached() {
            return Ok(cached);
        }
        let direction = if self.rtl { "rtl" } else { "ltr" };
        let autoprefixed = if self.autoprefix { "autoprefixed" } else { "" };
        let descriptor = format!(
            "{},{},{},{}",
            self.base.url_or_inline_display(),
            odoo::value::py_float_repr(self.base.last_modified().await?),
            direction,
            autoprefixed
        );
        self.base.set_unique_descriptor(descriptor.clone());
        Ok(descriptor)
    }

    /// `StylesheetAsset._fetch_content` (assetsbundle.py:1001): fetch and
    /// rewrite the content; the asset errors are recorded in the bundle's
    /// `css_errors` and the content becomes empty (`except AssetError`).
    async fn _fetch_content(&self) -> PipelineResult<String> {
        let result: PipelineResult<String> = async {
            let mut content = self.base.fetch_content().await?;
            // `if self.css_urls:` -- `None` and `{}` are falsy
            if !self.css_urls.is_empty() {
                content = replace_full_urls(&content, &self.css_urls);
            }
            let web_dir = os_path_dirname(self.base.url.as_deref())?;
            // `if self.rx_import:` -- `PreprocessedCSS.rx_import = None`
            if !self.kind.is_preprocessed() {
                content = replace_imports(&content, &web_dir);
            }
            // `if self.rx_url:` -- always set
            content = replace_urls(&content, &web_dir);
            // remove charset declarations, we only support utf-8
            content = RX_CHARSET.replace_all(&content, "").into_owned();
            Ok(content)
        }
        .await;
        match result {
            Ok(content) => Ok(content),
            Err(e) if e.is_asset_error() => {
                self.base.bundle.css_errors.lock().unwrap().push(e.message());
                Ok(String::new())
            }
            Err(e) => Err(e),
        }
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

    /// `StylesheetAsset.get_source` (assetsbundle.py:1036) and the
    /// `SassStylesheetAsset.get_source` override (assetsbundle.py:1081).
    pub async fn get_source(&self) -> PipelineResult<String> {
        // `content = self.inline or self._fetch_content()` (no cache read,
        // like the Python property)
        let fetched = match self.base.inline_truthy() {
            Some(inline) => inline.to_string(),
            None => self._fetch_content().await?,
        };
        if self.kind != StylesheetKind::Sass {
            return Ok(format!("/*! {} */\n{fetched}", self.base.id()));
        }
        // `SassStylesheetAsset.get_source`: dedent, then normalize the
        // indentation
        let mut content = super::textwrap_dedent(&fetched);
        let mut indent = self.indent.lock().unwrap();
        if indent.is_none() {
            if let Some(m) = RX_INDENT.find(&content) {
                let ind = m.as_str().to_string();
                if ind == SASS_REINDENT {
                    // Don't reindent the file if identation is the final
                    // one (reindent) -- the Python callback raises
                    // StopIteration, which leaves the content as is.
                    return Ok(format!("/*! {} */\n{content}", self.base.id()));
                }
                *indent = Some(ind);
            }
        }
        if let Some(indent) = indent.clone() {
            content = RX_INDENT
                .replace_all(&content, |caps: &Captures| {
                    caps.get(0).unwrap().as_str().replace(&indent, SASS_REINDENT)
                })
                .into_owned();
        }
        Ok(format!("/*! {} */\n{content}", self.base.id()))
    }

    /// `StylesheetAsset.minify` (assetsbundle.py:1040) -- and the
    /// `SassStylesheetAsset.minify` override (assetsbundle.py:1078): the sass
    /// assets are only wrapped in a header (their compilation already runs
    /// with `-t compressed`).
    pub async fn minify(&self) -> PipelineResult<String> {
        if self.kind == StylesheetKind::Sass {
            return self.with_header(None).await;
        }
        let content = self.content().await?;
        // remove existing sourcemaps, make no sense after re-mini
        let content = RX_SOURCE_MAP.replace_all(&content, "").into_owned();
        // comments
        let content = RX_CSS_COMMENT.replace_all(&content, "").into_owned();
        // space
        let content = RX_WHITESPACE_RUNS.replace_all(&content, " ").into_owned();
        let content = RX_BRACES.replace_all(&content, "$1").into_owned();
        self.with_header(Some(content)).await
    }

    /// `WebAsset.with_header` (assetsbundle.py:847).
    pub async fn with_header(&self, content: Option<String>) -> PipelineResult<String> {
        let content = match content {
            Some(content) => content,
            None => self.content().await?,
        };
        Ok(WebAssetBase::header(&self.base.name(), &content))
    }

    /// `PreprocessedCSS.get_command` (assetsbundle.py:1054) with the
    /// `SassStylesheetAsset` (assetsbundle.py:1100), `ScssStylesheetAsset`
    /// (assetsbundle.py:1145) and `LessStylesheetAsset` (assetsbundle.py:1154)
    /// overrides. A plain stylesheet has no compiler (`NotImplementedError`).
    pub fn get_command(&self) -> PipelineResult<Vec<String>> {
        match self.kind {
            StylesheetKind::Sass => {
                let sass = find_in_path("sass")
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "sass".to_string());
                Ok(vec![
                    sass,
                    "--stdin".into(),
                    "-t".into(),
                    "compressed".into(),
                    "--unix-newlines".into(),
                    "--compass".into(),
                    "-r".into(),
                    "bootstrap-sass".into(),
                ])
            }
            StylesheetKind::Scss => {
                let sassc = find_in_path("sassc")
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "sassc".to_string());
                Ok(vec![
                    sassc,
                    "--stdin".into(),
                    "--precision".into(),
                    SCSS_PRECISION.to_string(),
                    "--load-path".into(),
                    self.bootstrap_path()?.to_string_lossy().into_owned(),
                    "-t".into(),
                    SCSS_OUTPUT_STYLE.to_string(),
                ])
            }
            StylesheetKind::Less => {
                // `os.name == 'nt'` is a platform property; so is `cfg!(windows)`.
                let lessc = if cfg!(windows) {
                    find_in_path("lessc.cmd")
                } else {
                    find_in_path("lessc")
                }
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "lessc".to_string());
                Ok(vec![lessc, "-".into(), "--no-js".into(), "--no-color".into()])
            }
            StylesheetKind::Plain => Err(PipelineError::Odoo(OdooError::internal(
                "NotImplementedError: PreprocessedCSS.get_command",
            ))),
        }
    }

    /// `ScssStylesheetAsset.bootstrap_path` (assetsbundle.py:1110).
    fn bootstrap_path(&self) -> OdooResult<std::path::PathBuf> {
        file_path("web/static/lib/bootstrap/scss", &[], &[], true)
    }

    /// `PreprocessedCSS.compile` (assetsbundle.py:1057) and the
    /// `ScssStylesheetAsset.compile` override (assetsbundle.py:1117): Python
    /// tries the `libsass` binding first and falls back to the external
    /// `sassc` command when the import fails. The Rust stand-in for the
    /// binding is the pure-Rust `grass` compiler (same shape: compile in
    /// process with the bootstrap include path, `CompileError` on failure);
    /// without it the external command runs, like Python without the `sass`
    /// package. The `profiler.force_hook()` of the libsass branch is not run.
    pub fn compile(&self, source: &str) -> PipelineResult<String> {
        if self.kind == StylesheetKind::Scss {
            // `import sass as libsass` -- the binding compiles when importable
            let bootstrap = self.bootstrap_path()?;
            let options = grass::Options::default()
                .style(grass::OutputStyle::Expanded)
                .load_paths(&[bootstrap]);
            match grass::from_string(source.to_string(), &options) {
                Ok(css) => return Ok(css),
                // except libsass.CompileError as e: raise CompileError(e.args[0])
                Err(error) => return Err(PipelineError::Compile(error.to_string())),
            }
        }
        let command = self.get_command()?;
        // Popen(command, stdin=PIPE, stdout=PIPE, stderr=PIPE, encoding='utf-8')
        let mut child = match Command::new(&command[0])
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => {
                return Err(PipelineError::Compile(format!(
                    "Could not execute command {}",
                    py_repr_str(&command[0])
                )))
            }
        };
        // compiler.communicate(input=source) -- write from a thread, so a
        // child that fills its stdout pipe cannot deadlock us.
        let mut stdin = child.stdin.take().unwrap();
        let source_bytes = source.as_bytes().to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&source_bytes);
        });
        let output = child
            .wait_with_output()
            .map_err(|e| PipelineError::Odoo(OdooError::internal(format!("OSError: {e}"))))?;
        let _ = writer.join();
        let returncode = output.status.code().unwrap_or(-1);
        if returncode != 0 {
            // cmd_output = out + err
            let mut cmd_output = String::from_utf8_lossy(&output.stdout).into_owned();
            cmd_output.push_str(&String::from_utf8_lossy(&output.stderr));
            if cmd_output.is_empty() {
                cmd_output = format!("Process exited with return code {returncode}\n");
            }
            return Err(PipelineError::Compile(cmd_output));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

/// `ScssStylesheetAsset(None, inline=inline).compile(source)`
/// (base_document_layout.py:257, `web`'s `_get_css_for_preview`): a
/// bundle-less scss asset compiled with the scss pipeline. Python passes
/// ``None`` as the bundle (only its `.name` is read, on the error path); the
/// port stands a detached `BundleRef` up because the shared `WebAssetBase`
/// struct requires one. The compilation errors surface as `OdooError`
/// (`CompileError` is a `RuntimeError` in Python).
pub fn compile_inline_scss(
    env: &odoo_orm::environments::Environment,
    inline: &str,
    source: &str,
) -> OdooResult<String> {
    let bundle = BundleRef {
        env: env.clone(),
        name: String::new(),
        is_debug_assets: false,
        css_errors: std::sync::Arc::new(Mutex::new(Vec::new())),
    };
    let asset = StylesheetAsset::new(
        bundle,
        StylesheetKind::Scss,
        Some(inline.to_string()),
        None,
        None,
        None,
        false,
        false,
        Object::new(),
    )?;
    asset.compile(source).map_err(Into::into)
}

/// `os.path.dirname(self.url)` (assetsbundle.py:1013) -- Python raises
/// `TypeError` for a `None` url; so does the port.
fn os_path_dirname(url: Option<&str>) -> PipelineResult<String> {
    let Some(url) = url else {
        return Err(PipelineError::Odoo(OdooError::internal(
            "TypeError: expected str, got NoneType (os.path.dirname(None))",
        )));
    };
    Ok(match std::path::Path::new(url).parent() {
        Some(parent) => parent.to_string_lossy().into_owned(),
        None => url.to_string(), // os.path.dirname('/') == '/'
    })
}

/// `re.sub(self.rx_full_url, map_url, content)` (assetsbundle.py:1012): the
/// urls found in `css_urls` become the bundle binary links.
fn replace_full_urls(content: &str, css_urls: &Object) -> String {
    RX_FULL_URL
        .replace_all(content, |caps: &Captures| {
            let plain_url = caps
                .get(1)
                .map(|m| m.as_str())
                .unwrap_or("")
                .split('?')
                .next()
                .unwrap_or("");
            match css_urls.get(plain_url).and_then(Value::as_str) {
                Some(asset_url) => format!("url(\"{}\")", asset_url.replace('"', "%22")),
                // `return matched.group()`
                None => caps.get(0).unwrap().as_str().to_string(),
            }
        })
        .into_owned()
}

/// `self.rx_import.sub(r'@import \1{web_dir}/', content)` (assetsbundle.py:1016).
/// The Python regex carries a negative lookahead `(?!'|"|/|https?://)` after
/// the quote, which the `regex` crate does not support; it is evaluated by
/// hand on the text following each match (the engine retries one character
/// further when the assertion fails, which the loop reproduces).
fn replace_imports(content: &str, web_dir: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for m in RX_IMPORT.find_iter(content) {
        // the lookahead applies right after the captured quote
        let rest = &content[m.end()..];
        let excluded = rest.starts_with('\'')
            || rest.starts_with('"')
            || rest.starts_with('/')
            || rest.starts_with("http://")
            || rest.starts_with("https://");
        if excluded {
            // the Python engine retries one character further, but no other
            // `@import` can start inside the failed match: keep the text
            continue;
        }
        // replacement: `@import \1{web_dir}/`
        let quote = m.as_str().chars().last().unwrap_or('"');
        out.push_str(&content[last..m.start()]);
        out.push_str(&format!("@import {quote}{web_dir}/"));
        last = m.end();
    }
    out.push_str(&content[last..]);
    out
}

/// `self.rx_url.sub(r'url(\1{web_dir}/', content)` (assetsbundle.py:1022). The
/// Python regex carries a negative lookbehind `(?<!")` before `url` and a
/// negative lookahead `(?!'|"|/|https?://|data:|#{str)` after the optional
/// quote; both are evaluated by hand (the `regex` crate supports neither, and
/// a failed assertion makes the engine retry one character further, which the
/// loop reproduces).
fn replace_urls(content: &str, web_dir: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for m in RX_URL.find_iter(content) {
        // `(?<!")`: the character before `url` must not be a double quote
        let preceded_by_quote = m.start() > 0 && content.as_bytes()[m.start() - 1] == b'"';
        // `(?!...)`: what follows the optional quote must not be excluded
        let rest = &content[m.end()..];
        let excluded = rest.starts_with('\'')
            || rest.starts_with('"')
            || rest.starts_with('/')
            || rest.starts_with("http://")
            || rest.starts_with("https://")
            || rest.starts_with("data:")
            || rest.starts_with("#{str");
        if preceded_by_quote || excluded {
            // the Python engine retries one character further, but no other
            // `url(` can start inside the failed match: keep the text
            continue;
        }
        // replacement: `url(\1{web_dir}/`
        let matched = m.as_str();
        let quote = if matched.ends_with('\'') || matched.ends_with('"') {
            matched.chars().last().unwrap().to_string()
        } else {
            String::new()
        };
        out.push_str(&content[last..m.start()]);
        out.push_str(&format!("url({quote}{web_dir}/"));
        last = m.end();
    }
    out.push_str(&content[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::test_support;

    /// The golden strings computed with the Python source (see
    /// porting/tmp/probe_stylesheet_rx.py): `rx_import`, `rx_url` and
    /// `rx_full_url` behave like the Python `re.sub` calls, including the
    /// lookahead/lookbehind semantics.
    const SAMPLE: &str = "\n@import \"foo.css\";\n@import 'bar';\n@import \"https://x/y.css\";\n@import '/abs/path.css';\n@import \"quoted'.css\";\na { background: url(img/a.png); }\nb { background: url('img/b.png'); }\nc { background: url(#{str x}); }\nd { background: url(data:image/png;base64,xx); }\ne { background: \"url(c.png)\"; }\nf { background: xurl(y.png); }\ng { background: url(img/a.png?v=1#frag); }\n";

    /// `self.rx_import.sub(r'@import \1%s/' % (web_dir,), content)`
    #[test]
    fn replace_imports_matches_python() {
        assert_eq!(
            replace_imports(SAMPLE, "WEBDIR"),
            "\n@import \"WEBDIR/foo.css\";\n@import 'WEBDIR/bar';\n@import \"https://x/y.css\";\n@import '/abs/path.css';\n@import \"WEBDIR/quoted'.css\";\na { background: url(img/a.png); }\nb { background: url('img/b.png'); }\nc { background: url(#{str x}); }\nd { background: url(data:image/png;base64,xx); }\ne { background: \"url(c.png)\"; }\nf { background: xurl(y.png); }\ng { background: url(img/a.png?v=1#frag); }\n"
        );
    }

    /// `self.rx_url.sub(r"url(\1%s/" % (web_dir,), content)`
    #[test]
    fn replace_urls_matches_python() {
        assert_eq!(
            replace_urls(SAMPLE, "WEBDIR"),
            "\n@import \"foo.css\";\n@import 'bar';\n@import \"https://x/y.css\";\n@import '/abs/path.css';\n@import \"quoted'.css\";\na { background: url(WEBDIR/img/a.png); }\nb { background: url('WEBDIR/img/b.png'); }\nc { background: url(#{str x}); }\nd { background: url(data:image/png;base64,xx); }\ne { background: \"url(c.png)\"; }\nf { background: xurl(WEBDIR/y.png); }\ng { background: url(WEBDIR/img/a.png?v=1#frag); }\n"
        );
    }

    /// `re.sub(self.rx_full_url, map_url, content)` with a `css_urls` mapping.
    #[test]
    fn replace_full_urls_matches_python() {
        let mut css_urls = Object::new();
        css_urls.insert("img/a.png".to_string(), Value::from("/web/assets/x/font.woff"));
        css_urls.insert("img/b.png".to_string(), Value::from("/web/assets/x/f\"ont.woff"));
        let content =
            "a{background:url(img/a.png?v=1)}b{background:url('img/b.png')}c{background:url(other.png)}";
        assert_eq!(
            replace_full_urls(content, &css_urls),
            "a{background:url(\"/web/assets/x/font.woff\")}b{background:url(\"/web/assets/x/f%22ont.woff\")}c{background:url(other.png)}"
        );
    }

    /// `StylesheetAsset.minify` (assetsbundle.py:1040) -- golden strings
    /// computed with the Python source (porting/tmp/probe_stylesheet_golden.py).
    #[test]
    fn minify_matches_python() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = StylesheetAsset::new_inline(
            bundle,
            "/*# sourceMappingURL=x.map */\n/* a comment */\nbody {\n  color: red;\n}\n".to_string(),
        )
        .unwrap();
        assert_eq!(
            asset.minify().await.unwrap(),
            "\n/* <inline asset> */\n body{color: red;}"
        );
        });
    }

    /// `SassStylesheetAsset.get_source` (assetsbundle.py:1081): the dedent and
    /// the reindent, and the StopIteration that leaves the content unchanged
    /// when the first indentation already is the final one.
    #[test]
    fn sass_get_source_matches_python() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        // tabs reindented to four spaces
        let asset = StylesheetAsset::new(
            bundle.clone(),
            StylesheetKind::Sass,
            Some("\n.rule1\n\t.child\n\t\tcolor: red\n".to_string()),
            None,
            None,
            None,
            false,
            false,
            Object::new(),
        )
        .unwrap();
        let source = asset.get_source().await.unwrap();
        assert!(source.starts_with("/*! "), "{source}");
        assert!(source.ends_with("\n\n.rule1\n    .child\n        color: red\n"), "{source}");
        // the indentation is kept on the asset, like Python's `self.indent`
        assert_eq!(asset.indent.lock().unwrap().as_deref(), Some("\t"));
        // an indentation equal to `reindent` stops the reindentation
        let asset = StylesheetAsset::new(
            bundle,
            StylesheetKind::Sass,
            Some("  .rule1\n    color: blue\n".to_string()),
            None,
            None,
            None,
            false,
            false,
            Object::new(),
        )
        .unwrap();
        assert_eq!(
            asset.get_source().await.unwrap(),
            // `String + &String` is broken workspace-wide by the foreign
            // `impl Add<LazyGettext> for String` (translate/lazy.rs) -- the
            // format! keeps the header assembly independent of it
            format!("/*! {} */\n.rule1\n    color: blue\n", asset.base.id())
        );
        });
    }

    /// `SassStylesheetAsset.minify` (assetsbundle.py:1078): only the header.
    #[test]
    fn sass_minify_only_header() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = StylesheetAsset::new(
            bundle,
            StylesheetKind::Sass,
            Some(".rule1\n  color: red\n".to_string()),
            None,
            None,
            None,
            false,
            false,
            Object::new(),
        )
        .unwrap();
        assert_eq!(
            asset.minify().await.unwrap(),
            "\n/* <inline asset> */\n.rule1\n  color: red\n"
        );
        });
    }

    /// `StylesheetAsset.get_source` (assetsbundle.py:1036) for a plain asset.
    #[test]
    fn plain_get_source() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = StylesheetAsset::new_inline(bundle, "body{color:red}".to_string()).unwrap();
        let source = asset.get_source().await.unwrap();
        assert!(source.starts_with("/*! "), "{source}");
        assert!(source.ends_with(" */\nbody{color:red}"), "{source}");
        // the marker id is what `rx_css_split` matches in `preprocess_css`
        let id = source
            .split("/*! ")
            .nth(1)
            .unwrap()
            .split(" */")
            .next()
            .unwrap()
            .to_string();
        assert_eq!(id, asset.base.id());
        });
    }

    /// `PreprocessedCSS.get_command` (assetsbundle.py:1054) and the sass
    /// override (assetsbundle.py:1100): the arguments after the binary (the
    /// binary itself depends on what `find_in_path` finds on the machine).
    #[test]
    fn sass_get_command_arguments() {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = StylesheetAsset::new(
            bundle,
            StylesheetKind::Sass,
            None,
            Some("/x.scss".to_string()),
            None,
            None,
            false,
            false,
            Object::new(),
        )
        .unwrap();
        let command = asset.get_command().unwrap();
        assert_eq!(
            &command[1..],
            ["--stdin", "-t", "compressed", "--unix-newlines", "--compass", "-r", "bootstrap-sass"]
        );
    }

    /// `PreprocessedCSS.get_command` raises NotImplementedError for a plain
    /// stylesheet (assetsbundle.py:1055).
    #[test]
    fn plain_get_command_is_not_implemented() {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        let asset = StylesheetAsset::new_inline(bundle, "body{}".to_string()).unwrap();
        let err = asset.get_command().unwrap_err();
        assert!(matches!(err, PipelineError::Odoo(_)));
        assert!(err.message().contains("NotImplementedError"));
    }

    /// `os.path.dirname(self.url)` (assetsbundle.py:1013).
    #[test]
    fn dirname() {
        assert_eq!(os_path_dirname(Some("/a/b/c.css")).unwrap(), "/a/b");
        assert_eq!(os_path_dirname(Some("c.css")).unwrap(), "");
        assert_eq!(os_path_dirname(Some("/x")).unwrap(), "/");
        assert!(os_path_dirname(None).is_err());
    }

    /// `StylesheetAsset._fetch_content` (assetsbundle.py:1032): the asset
    /// errors of a plain asset go to the bundle's `css_errors` and the
    /// content becomes empty.
    #[test]
    fn fetch_error_records_css_error() {
        test_support::block_on(async {
        let env = test_support::detached_env();
        let bundle = test_support::bundle_ref(&env, "test.bundle");
        // an asset whose file does not exist: the url is set (the WebAsset
        // constructor requires an url or an inline content) and the filename
        // misses on disk
        let asset = StylesheetAsset::new(
            bundle.clone(),
            StylesheetKind::Plain,
            None,
            Some("/test_assetsbundle/static/missing.css".to_string()),
            Some("does/not/exist.css".to_string()),
            None,
            false,
            false,
            Object::new(),
        )
        .unwrap();
        assert_eq!(asset._fetch_content().await.unwrap(), "");
        // the recorded error is the AssetNotFound of the fetch, carrying the
        // asset *name* (the url), like Python's
        // `AssetNotFound('File %s does not exist.' % self.name)`
        assert_eq!(bundle.css_errors.lock().unwrap().len(), 1);
        assert!(
            bundle.css_errors.lock().unwrap()[0]
                .contains("File /test_assetsbundle/static/missing.css does not exist."),
            "{:?}",
            bundle.css_errors.lock().unwrap()[0]
        );
        });
    }

    /// The scss tests need `ScssStylesheetAsset.bootstrap_path` to resolve:
    /// a temporary addons directory with the (empty) bootstrap scss folder is
    /// pushed on the addons_path for their duration. Serialized with the
    /// other config-mutating tests.
    fn with_bootstrap_addons_path(
        body: impl FnOnce() -> OdooResult<()>,
    ) -> OdooResult<()> {
        let _guard = test_support::config_lock();
        let temp = tempfile::tempdir().map_err(|e| OdooError::internal(format!("tempdir: {e}")))?;
        std::fs::create_dir_all(temp.path().join("web/static/lib/bootstrap/scss"))
            .map_err(|e| OdooError::internal(format!("mkdir: {e}")))?;
        let saved = odoo::config::config().addons_path.clone();
        odoo::config::update_config(|cfg| {
            cfg.addons_path = vec![temp.path().to_string_lossy().into_owned()]
        });
        let result = body();
        odoo::config::update_config(|cfg| cfg.addons_path = saved);
        result
    }

    /// `ScssStylesheetAsset.compile` (assetsbundle.py:1117): the scss compiles
    /// through the libsass stand-in (grass) with expanded output.
    #[test]
    fn scss_compile_expands_and_evaluates() {
        with_bootstrap_addons_path(|| {
            let env = test_support::detached_env();
            let asset = StylesheetAsset::new(
                test_support::bundle_ref(&env, "test.bundle"),
                StylesheetKind::Scss,
                Some("// css_for_preview".to_string()),
                None,
                None,
                None,
                false,
                false,
                Object::new(),
            )
            .unwrap();
            let css = asset.compile("$c: red; .a { color: $c; }")?;
            assert!(css.starts_with(".a {\n  color: red;\n}"), "{css}");
            Ok(())
        })
        .unwrap();
    }

    /// `ScssStylesheetAsset.compile` of a broken source raises `CompileError`
    /// (assetsbundle.py:1142).
    #[test]
    fn scss_compile_error_is_compile_error() {
        with_bootstrap_addons_path(|| {
            let env = test_support::detached_env();
            let asset = StylesheetAsset::new(
                test_support::bundle_ref(&env, "test.bundle"),
                StylesheetKind::Scss,
                Some("// css_for_preview".to_string()),
                None,
                None,
                None,
                false,
                false,
                Object::new(),
            )
            .unwrap();
            let err = asset.compile(".a { color: ; }").unwrap_err();
            assert!(matches!(err, PipelineError::Compile(_)), "{err:?}");
            Ok(())
        })
        .unwrap();
    }

    /// `compile_inline_scss` (the `ScssStylesheetAsset(None, inline=...)`
    /// shape of `web`'s `_get_css_for_preview`).
    #[test]
    fn compile_inline_scss_compiles() {
        with_bootstrap_addons_path(|| {
            let env = test_support::detached_env();
            let css = super::compile_inline_scss(
                &env,
                "// css_for_preview",
                "$p: #123456; body { color: $p; }",
            )?;
            assert!(css.starts_with("body {\n  color: #123456;\n}"), "{css}");
            // a syntax error surfaces as an OdooError
            assert!(super::compile_inline_scss(&env, "", ".a { color: ; }").is_err());
            Ok(())
        })
        .unwrap();
    }
}
