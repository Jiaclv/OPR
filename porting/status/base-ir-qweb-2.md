# base-ir-qweb-2

- Crate: crates/addons/base
- Source: addons/base/models/ir_qweb.py L1719-3122 (`IrQweb` part 2)
- Status: partial

## Ported

- `ir_qweb_2.rs` (entry): the shared `CompileContext` (port of the Python
  `compile_context` dict: `ref`, `ref_name`, `ref_xml`, `nsmap`,
  `_qweb_error_path_xml`, `make_name` (NameGen), `template_functions`
  (FunctionMap), `iter_directives` (position in the eval order — the nested
  `_compile_directives` calls consume it like the Python iterator),
  `qweb_attrs_created`, `_text_concat`, `options`), the module-level constants
  this part needs (VOID_ELEMENTS, RSTRIP/LSTRIP/FIRST_RSTRIP/VARNAME regexes,
  SPECIAL_DIRECTIVES incl. MOVABLE_BRANDING, T_CALL_SLOT, WHITESPACE_REGEX —
  duplicated from unit base-ir-qweb's range), the text helpers (`escape`,
  `unquote_plus`, `has_malicious_scheme` — hand-rolled look-around because the
  regex crate has none, `indent_code` with its own textwrap.dedent/indent),
  the element helpers (element_prefix/element_tags, element_open_tag_xml,
  clear_attrib, attrib_repr, getpath), the pure extension `ModelDef`
  (`ModelMeta::extending(&["ir.qweb"])`) registering the dynamically callable
  methods, and `defs()`.
- `ir_qweb_2/compile.rs`: `_directives_eval_order`, `_compile_root`,
  `_compile_node`, `_compile_static_node`, `_compile_directives`,
  `_compile_directive` (dispatch + profiling enter/leave), and every
  `_compile_directive_*` (debug, options, consumed_options, att, tag_open,
  tag_close, set, value, valuef, inner_content, if, elif, else, groups,
  foreach, as, out, field, call, lang, call_assets, log) — full code
  generation over `(&Records, &XmlNode, &mut CompileContext, level)`, plus the
  `directives_eval_order_m` registration wrapper.
- `ir_qweb_2/rendering.rs`: `_debug_trace`, `_render_attributes`,
  `_post_processing_att` (+ `_get_field`, `_get_widget`, `field_type_name`),
  registration wrappers for `_post_processing_att`, `_render_attributes`,
  `_get_widget`.
- `ir_qweb_2/assets.rs`: `_get_asset_nodes`, `_get_asset_links`,
  `_generate_asset_links_cache`, `_get_asset_content`, `_get_asset_bundle`,
  `_links_to_nodes`, `_link_to_node`, `_generate_asset_links`,
  `_get_asset_link_urls`, `_pregenerate_assets_bundles`,
  `_get_bundles_to_pregenarate`, `_get_bundles_from_views`,
  `_get_lazy_bundles_from_js`, all registered; plus the local ports of
  `glob.iglob('**/src/**/*.js')` and of the `loadBundle(...)` regex (the regex
  crate has no backreferences).
- Tests (33, no database): directives eval order, the validation directives
  (`as`, `value`, `valuef`, `consumed_options`, `else`, `elif`), the foreach
  error messages of `base/tests/test_ir_qweb.py::test_foreach_as_error_*`,
  the `t-debug` code line in dev mode, the `t-field` tag assertions, the
  t-call/t-lang/call-assets/log guards, escape/unquote_plus/malicious-scheme,
  indent_code/getpath/element_tags/CompileContext (iterator + make_name),
  `_post_processing_att` (static marker, javascript: sanitization incl.
  percent-encoded and whitespace-hidden schemes), `_render_attributes`,
  `_link_to_node`/`_links_to_nodes` node shapes, the lazy-bundle scanner, and
  `_get_widget` against a stub `ir.qweb.field.value_to_html` (verifies the
  dynamic calling convention with `options` by keyword).

## Not ported (todo!() in code)

Unit-boundary seams — the `ir.qweb` methods defined before L1719 belong to
unit base-ir-qweb; the shared `CompileContext` representation of the two units
must be settled at integration, so each call site is a `todo!`:
- `_is_static_node` (ir_qweb.py:1460) — seam in `compile.rs`
- `_pre_processing_att` (ir_qweb.py:1475) — seam in `compile.rs`
- `_append_text` (ir_qweb.py:1419) — seam in `compile.rs`
- `_rstrip_text` (ir_qweb.py:1426) — seam in `compile.rs`
- `_flush_text` (ir_qweb.py:1440) — seam in `compile.rs`
- `_compile_expr` (ir_qweb.py:1656) — seam in `compile.rs`
- `_compile_format` (ir_qweb.py:1480) — seam in `compile.rs`
- `_compile_bool` (ir_qweb.py:1691) — seam in `compile.rs`
- `el.nsmap` — odoo_tools::xml_utils (sxd-document tree) does not expose the
  namespace declarations; `element_nsmap()` is a seam in `compile.rs`. Every
  `el.nsmap` branch of `_compile_node`/`_compile_static_node`/
  `_compile_directive_att`/`_compile_directive_inner_content`/
  `_compile_directive_call` waits for it (the namespace-free branches are
  complete).
- `_debug_trace` — `breakpoint()`/`__import__(debugger).set_trace()`: the
  Python debugger invocation has no Rust equivalent (seams in `rendering.rs`;
  the unsupported-value error is ported).
- `converter.record_to_html` (ir_qweb.py:2893) and `converter.attributes`
  (ir_qweb.py:2894) — the `ir.qweb.field.*` converters are unit
  base-ir-qweb-render, and `Records` cannot travel through a dynamic call, so
  the converters' calling convention for the `record` argument is theirs to
  set (seams in `rendering.rs`).
- `AssetsBundle(...)` (ir_qweb.py:2980), `AssetsBundle.get_links`
  (ir_qweb.py:3043-3045), `AssetsBundle.js/.css/.binaries/.bin`
  (ir_qweb.py:3068-3078) — unit base-assets (seams in `assets.rs`).
- `Manifest.for_addon(module).static_path` (ir_qweb.py:3114) — odoo.modules,
  unit modules-loading (seam in `assets.rs`).
- `_compile_directive_placeholder` dispatch (ir_qweb.py:1931) — defined by the
  html_editor addon, not ported (todo in the `compile_directive` match).

## Dropped (no Rust equivalent needed)

- The profiling wrappers around `_compile`/`_generate_code` (ir_qweb.py
  L1019-1037, part 1) — not in this range. The `_compile_directive`
  enter/leave profiling code generation IS ported.
- Python-specific text of the generated code is kept verbatim — nothing
  dropped there.

## Deviations from the Python behaviour

- `compile_directives` "unordered directives" loop passes the leftover Python
  loop variable `directive` (always `'tag-close'`) to `_compile_directive`,
  exactly as the Python does (ir_qweb.py:1923); a comment marks it.
- `_generate_asset_links_cache`'s conditional ormcache
  (`@tools.conditional('xml' not in dev_mode, api.ormcache(...))`) is
  registered unconditionally, with argument names as cache keys (the port's
  ormcache has no callable key expressions).
- `t-consumed-options` is always set to `'True'` by
  `_compile_directive_options` (the Python does too — `str(bool(code))` where
  `code` is never empty); the port keeps the general form.
- `_link_to_node`'s `media` attribute stays `null` in the dict (Python:
  `None`), skipped at rendering because only truthy-or-str values are
  rendered.
- Logging goes through `odoo::netsvc::Logger` (the `log` crate is not a
  dependency of this crate); `_logger.runbot(...)` is emitted as info.
- The external-asset sentinel (`EXTERNAL_ASSET`) of `_get_asset_content` is
  compared against `Value::null`: the sentinel object cannot travel through a
  dynamic call, so `ir.asset._get_asset_paths` (unit base-mixins) must encode
  it the same way — see "For the integrator".
- `expr_foreach.isdigit()` is ported as `chars().all(char::is_numeric)`
  (unicode digits), with `int()` falling back to 0 for non-ASCII-digit
  numerics instead of parsing them.
- The tests use a hand-rolled `block_on` (poll loop with `Waker::noop`): the
  unit crate has no async runtime dependency. The awaited futures are all
  in-memory.

## Dependencies added

- none.

## For the integrator

- Wire the compile pipeline: `_generate_code` (unit base-ir-qweb) must call
  `ir_qweb_2::compile_root(recs, &element, &mut CompileContext, level)`; the
  two units must agree on ONE `CompileContext` definition (this unit's has
  every key the Python dict carries; part 1 fills `ref`, `ref_name`, `ref_xml`,
  `nsmap`, `options`, `make_name`), and replace the eight `todo!` seams at the
  bottom of `ir_qweb_2/compile.rs` (and `element_nsmap`) with calls to the
  part-1 methods.
- The compile pipeline functions are free functions, not registered methods:
  their element/`CompileContext` arguments cannot marshal through
  `recs.call(...)`. Addons overriding them (website overrides
  `_compile_root`, html_editor adds the `placeholder` directive) must be
  wired through the same free-function seam; `has_compile_handler` in
  `compile.rs` must be extended for added directives.
- Registered (dynamic) methods of this part: `_directives_eval_order`,
  `_post_processing_att`, `_render_attributes`, `_get_widget`, and the whole
  asset family (`_get_asset_nodes`, `_get_asset_links`,
  `_generate_asset_links_cache` [ormcache "assets"], `_get_asset_content`,
  `_get_asset_bundle`, `_links_to_nodes`, `_link_to_node`,
  `_generate_asset_links`, `_get_asset_link_urls`,
  `_pregenerate_assets_bundles`, `_get_bundles_to_pregenarate`,
  `_get_bundles_from_views`, `_get_lazy_bundles_from_js`). `_get_field` is
  NOT registered (recordset argument); `_get_widget` calls its converter via
  `recs.model("ir.qweb.field.<type>").call("value_to_html", &[value],
  {"options": ...})` — unit base-ir-qweb-render should implement
  `value_to_html(self, value, options)` with that convention and define the
  `record_to_html`/`attributes` convention for `Records` arguments.
- `ir.asset._get_asset_params` / `_get_asset_paths` (unit base-mixins) must
  return/encode the EXTERNAL_ASSET sentinel as `null` (see Deviations).
- `AssetsBundle` (unit base-assets) takes over the four `todo!` seams of
  `assets.rs`; `Manifest.for_addon`/`static_path` (unit modules-loading) the
  one of `_get_lazy_bundles_from_js`.
- `website/models/ir_qweb.py` (not ported) overrides `_compile_root`,
  `_pre_processing_att`, `_post_processing_att`, `_get_template`,
  `_get_template_cache_keys` — the first/third land on this unit's seams.
- The duplicated module-level constants (VOID_ELEMENTS, the regexes,
  SPECIAL_DIRECTIVES, T_CALL_SLOT, WHITESPACE_REGEX, `indent_code`) should be
  hoisted to one place shared with unit base-ir-qweb once both compile
  together.


## Integration pass (base-integration)
Integration pass: ONE CompileContext (this unit's definition, plus the `template` field); the eight compile.rs seams call the part-1 functions of `ir_qweb::{compiler, pyexpr}`; `_generate_code` calls `compile_root`. `element_nsmap` stays a todo (odoo_tools::xml_utils has no namespace accessors).
