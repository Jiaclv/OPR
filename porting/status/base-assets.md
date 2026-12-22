# base-assets
- Crate: odoo_addon_base (`crates/addons/base`)
- Source: `addons/base/models/assetsbundle.py` (all classes, 1190 lines)
- Status: complete

## Ported
- `src/models/assetsbundle.rs` (entry): the module constants (`ANY_UNIQUE`, `EXTENSIONS`,
  `TRACKED_BUNDLES`, `rx_css_import`, `rx_preprocess_imports`, `rx_css_split`), the exception
  family (`CompileError`, `AssetError`, `AssetNotFound`, `XMLAssetError` → one `PipelineError`
  enum converting to `OdooError::Internal` at the boundaries), and `AssetsBundle` with every
  method: `__init__`, `get_links`, `get_link`, `get_version`, `get_checksum` (sha512 via the
  `sha2` crate, `[:64]` like Python), `get_asset_url`, `_unlink_attachments`, `is_css`,
  `_clean_attachments`, `get_attachments`, `save_attachment` (mimetype table, `with_user(SUPERUSER_ID)`,
  the `bus.bus._sendone('broadcast', 'bundle_changed', ...)` for `TRACKED_BUNDLES`), `js`,
  `js_with_sourcemap` (odoo_tools `SourceMapGenerator`), `generate_xml_bundle`, `xml`,
  `css`, `css_with_sourcemap`, `preprocess_css` (kind loops, `rx_css_split` fragment split with
  Python's capture-group semantics via a `split_with_captures` helper, at-rules asset insertion,
  `_content` reassignment), `compile_css` (@import sanitize + duplicate removal + `css_errors`),
  `autoprefix_css` (the 7 vendor-prefix rules), `run_rtlcss` (`rtlcss.cmd` on Windows, config
  `base/data/rtlcss.json`, version probe fallback, `css_errors`), `get_preprocessor_error`,
  `get_rtlcss_error`, `bin`.
- `src/models/assetsbundle/web_assets.rs`: `WebAsset` → `WebAssetBase` (`__init__` inline/url
  check, `generate_error`, `id` (uuid v4), `unique_descriptor`, `name`, `stat`
  (`ir.attachment._get_serve_attachment` + `ensure_one` → `AssetNotFound`), `last_modified`
  (getmtime / write_date / -1 fallbacks), `content` cache, `_fetch_content` (file_open with
  `EXTENSIONS` filter / attachment raw, the UnicodeDecodeError/OSError/Exception mapping),
  `with_header`) and the overrides `JavascriptAsset` (`is_transpiled`/`content` via
  `odoo_tools::js_transpiler`, `minify` cursor cache `assets_js_transpiled`,
  `_fetch_content` → `console.error`, `with_header(minimal)`), `XMLAsset`
  (`_fetch_content` parse/normalize with remove_comments, `generate_error` → `XMLAssetError`,
  comment-box `with_header`), `BinaryAsset` (extension from filename, bytes `_fetch_content`,
  pass-through `with_header`).
- `src/models/assetsbundle/stylesheets.rs`: `StylesheetAsset`, `PreprocessedCSS`,
  `SassStylesheetAsset`, `ScssStylesheetAsset`, `LessStylesheetAsset` → one struct with a
  `StylesheetKind` (`is_preprocessed` for the `isinstance` checks). `rx_full_url`/`rx_import`/
  `rx_url`/`rx_sourceMap`/`rx_charset`/`rx_indent` substitutions (the two Python lookarounds are
  evaluated by hand around regex-crate matches — verified against Python probes), `get_source`
  (+ Sass dedent/reindent with the StopIteration semantics), `minify` (regex minifier; Sass =
  header only), `get_command` per kind (`sass`/`sassc`+`bootstrap_path`/`lessc(.cmd)` via
  `find_in_path`), `compile` (Popen → `std::process::Command` with a stdin writer thread, the
  `CompileError` mapping).
- `src/models/assetsbundle/test_support.rs`: the test fixtures — a detached `Environment`
  (no database) and the `ir.asset._get_asset_bundle_url` method (ir_asset.py:88-89) registered
  as a fixture, plus a std-only `block_on` for the async tests.
- `defs()`: empty — the Python file defines no `models.Model` class.
- 50 unit tests (`#[test]` + `test_support::block_on`; the unit scratch crate has no tokio
  dev-dependency — switching them to `#[tokio::test]` is mechanical): constants, external-assets
  filtering, checksum/version (golden sha512 values computed with Python `hashlib`,
  incl. the ltr/rtl stylesheet descriptors), asset-url composition and debug/min links,
  `get_links` order (externals first, then css/js; one min link per binary), `preprocess_css`
  plain-asset output, `autoprefix_css` goldens, `compile_css` sanitize/error paths,
  `get_preprocessor_error`/`get_rtlcss_error`, `xml()` blocks and every error branch
  (`Could not parse file:`, `Template name is missing.`, invalid inherit mode, fetch errors),
  `generate_xml_bundle` (registerTemplate/Extension, missing parents), `xml:space` serialization
  parity with lxml, the js/xml debug header boxes (goldens from the Python code), `dedent`,
  uuid shape/uniqueness, `source_root_of`, `split_with_captures`, stylesheet regex goldens
  (rx_import/rx_url/rx_full_url incl. the lookaround semantics and `css_urls` rewriting),
  Sass get_source/minify, `get_command` arguments, error-to-css_errors recording.

## Not ported (todo!() in code)
- `JavascriptAsset.minify` — the call `rjsmin(self.content)` uses the Python library `rjsmin`,
  which has no equivalent in this workspace; the body is a `todo!` naming the library
  (`assetsbundle.py:893`, in `web_assets.rs`). Minified (`min.js`) bundle generation panics
  until a Rust JS minifier exists; debug bundles (`js_with_sourcemap`) are fully functional.

## Dropped (no Rust equivalent needed)
- `ScssStylesheetAsset.compile`'s libsass branch — Python tries `import sass as libsass` and
  falls back to the external `sassc` command; Rust has no libsass binding, so the fallback
  always runs (identical to Python without the `sass` package installed). The
  `profiler.force_hook()` of that branch is not run.
- `AssetsBundle.__init__`'s `env=None → request.env` default — the port takes the environment
  as a required argument (`odoo.http.request` belongs to the HTTP layer; every in-tree caller
  passes `env`).
- The `self.env and` truthiness of the `save_attachment` bus check (`self.env` is always set).

## Deviations from the Python behaviour
- `AssetsBundle::new` is `async`: a css bundle that follows binaries calls
  `ir.qweb._get_asset_links` (Python does it in `__init__`).
- `last_modified` from `ir.attachment.write_date` interprets the naive UTC datetime as UTC;
  Python's `.timestamp()` reads it as local time (same result on a UTC server).
- `xml()` returns the blocks with the elements already serialized (`get_template` applied at
  parse time) because the parsed lxml trees are function-local in Rust. The sxd serializer may
  reorder attributes (lxml keeps document order) and declares `xmlns:xml` — the declaration is
  dropped in `get_template`, so `xml:space="preserve"` matches lxml; the attribute order of
  multi-attribute elements may differ from the Python bundle bytes (semantics unchanged).
- `etree.XMLParser(recover=True, ns_clean=True, remove_comments=True)` has no direct
  equivalent: the port parses strictly and removes the comments after parsing (the error paths
  the Python tests exercise — tag mismatches — fail in both).
- WebAsset.name may be `None` in Python (rendered `None` by the f-strings using it); the port
  returns that rendering directly.
- The JS minify cursor cache stores `Value::Object` under `assets_js_transpiled` with the key
  rendered as `filename:float` (Python keys are tuples); the last_modified float is rendered
  with `py_float_repr`, like Python's `str()`.
- The empty filename is falsy like Python (`filename_truthy`), so an asset with an empty
  filename resolves through `ir.attachment` (this is what produces
  `Could not get content for ...` for missing files, as in `test_05_file_not_found`).
- Tests: the unit scratch crate has no tokio dev-dependency, so the async tests run through a
  std-only `block_on` helper in `test_support.rs` (they can be switched to `#[tokio::test]`
  once the crate carries tokio as a dev-dependency). The `ir.asset` fixture replicates
  ir_asset.py:88 (one line) until unit base-mixins provides the real method at runtime.

## Dependencies added
- none by this unit. Uses the deps the integrator added to `crates/addons/base/Cargo.toml`:
  `sha2` (get_checksum), `uuid` (asset ids), `log` (the `_logger` calls, target
  `odoo.addons.base.models.assetsbundle`), plus the pre-existing `odoo`, `odoo-tools`,
  `odoo-orm`, `regex`, `chrono`. `glob`/`odoo-http`/`hmac`/`pbkdf2`/`rand`/`chrono-tz`/`sha1`/
  `base64` are unused by this unit.

## For the integrator
- `defs()` is empty by design (no model class in the Python file); keep the generated
  `pub mod assetsbundle;` + `assetsbundle::defs()` in `src/models.rs`.
- The submodule files live in `src/models/assetsbundle/` (`web_assets.rs`, `stylesheets.rs`,
  `test_support.rs`) and are declared with explicit `#[path = "assetsbundle/..."]` inside
  `assetsbundle.rs`, so they resolve identically in the real crate and in the unit scratch
  crate.
- The single `todo!` is `rjsmin` in `JavascriptAsset::minify` (`web_assets.rs`, assetsbundle.py:893):
  a Rust JS minifier (or a decision to keep serving unminified js) is needed for `min.js`
  bundles; everything else of the file is functional.
- `ir.qweb` (unit base-ir-qweb*) calls this module (`_get_asset_bundle` → `AssetsBundle::new`,
  `get_links`, `js`, `css`, `bin`, `get_version`); the public API mirrors the Python names.
- `_get_asset_links` (ir.qweb), `_get_asset_bundle_url` (ir.asset), `_get_serve_attachment`,
  `_file_delete` (ir.attachment) and `bus.bus._sendone` are dynamic ORM calls — they need the
  corresponding models registered at runtime.
