# base-ir-qweb
- Crate: odoo_addon_base (`crates/addons/base/src/models/ir_qweb.rs` + `ir_qweb/` submodules)
- Source: `addons/base/models/ir_qweb.py` L1-1716 (unit table of ADDON_BRIEF; the
  base-ir-qweb-render skeleton header mentioning L499-693 contradicts the table —
  see "For the integrator")
- Status: partial — the compilation front-end (expression compiler, code
  generation, context/text helpers) is complete and tested; the execution side
  (generator-driven rendering) is `todo!()` until the QWeb engine exists.

## Ported
- `ir_qweb.rs`: the `IrQweb` ModelDef (`ir.qweb`, `models.AbstractModel`,
  `_description='Qweb'`), `defs()`; submodules wired with explicit `#[path]`.
- `ir_qweb/helpers.rs` (Python L411-697): `VOID_ELEMENTS`, `ALLOWED_KEYWORD`
  (the 13 keywords + the `_BUILTINS` names, verified against
  `tools/safe_eval/evaluation.py:336`), `RSTRIP_REGEXP` / `LSTRIP_REGEXP` /
  `FIRST_RSTRIP_REGEXP` / `VARNAME_REGEXP` / `TO_VARNAME_REGEXP`,
  `SPECIAL_DIRECTIVES` (incl. `MOVABLE_BRANDING`), `T_CALL_SLOT`,
  `ETREE_TEMPLATE_REF` counter, `MALICIOUS_SCHEMES` (the negative-lookahead
  regex hand-rolled — `regex` has no look-around), `WHITESPACE_REGEX`;
  `_id_or_xmlid`, `indent_code` (`textwrap.dedent`+`indent`+`strip`),
  `keep_query`; a CPython-faithful `python_repr`; `QWebError`/`QWebErrorInfo`
  (+ `Display` of `__str__`), `QwebCallParameters` (+ `__repr__`),
  `QwebScope`, `RenderItem`, `QwebStackFrame`, `Process` (the per-render
  `process` dict), `TemplateFunction`, `QwebContent`, `qweb_json_dumps`
  (`qwebJSON.dumps`).
- `ir_qweb/pyexpr.rs` (Python L1478-1715): a python-expression tokenizer
  reproducing `tokenize.tokenize` on the `({expr})` wrapper (NAME/NUMBER/
  STRING with prefixes, f-strings with the Python 3.12+ token shapes and the
  doubled-brace collapse, NL/COMMENT tokens, `(row, col)` positions);
  `_compile_expr_tokens` (the three passes: lambda/`for` argument scan,
  bracket-group replacement with the QWEB token, namespaced emission with the
  exact spacing bookkeeping); `_compile_expr` (TokenError ->
  `Can not compile expression: ..`, `__` rejection, lambda-default
  rejection); `_compile_format` (`FORMAT_REGEX` of translate.py);
  `_compile_bool`; `_compile_to_str`.
- `ir_qweb/compiler.rs` (Python L1417-1476): `CompileContext` (the
  `compile_context` dict minus the etree keys, which borrow their tree),
  `_append_text`, `_rstrip_text`, `_flush_text`, `_is_static_node`,
  `_remove_translate_suffix`, `_pre_processing_att`.
- `ir_qweb/engine.rs` (methods with `def` in L699-1716): `_render` (model),
  `_render_iterall`, `_get_error_info`, `_get_template_cache_keys`,
  `_get_template_info` (dynamic `ir.ui.view._get_cached_template_info` call),
  `_compile`, `_generate_code_cached` (`ormcache("templates", ...)`
  registered), `_generate_code_uncached`, `_generate_code` (full code
  assembly: options, def_name, `make_name`, the `_content`/entry wrappers,
  `template_options`/`template_functions` source lines), `_get_template`
  (free fn), `_preload_trees` (free fn), `_get_preload_attribute_xmlids`
  (model), `_get_converted_image_data_uri`, `_prepare_environment` (+
  internal values builder), `_compile_expr`, `_compile_format`,
  `_compile_bool`, `_compile_to_str`, `prepare_globals`
  (`__prepare_globals`). 16 methods registered on the model.

## Not ported (todo!() in code)
- `_render_iterall` body (ir_qweb.py:764) — consumes compiled generator
  functions; the QWeb render engine does not exist yet.
- `_get_error_info` (ir_qweb.py:896) — reads the python traceback of the
  generated code.
- `QwebContent.__str__` rendering (ir_qweb.py:644).
- `_generate_code` -> `_compile_root` (ir_qweb.py:1186) — unit base-ir-qweb-2.
- `_compile` `.xml` file branch (ir_qweb.py:1004) — `Manifest.for_addon`
  (unit modules-loading) + etree loading.
- `_preload_trees` (ir_qweb.py:1290) — `ir.ui.view._preload_views` returns
  etree trees over the `Value` boundary (unit base-ir-ui-view).
- `_get_converted_image_data_uri` webp branch (ir_qweb.py:1342) —
  `BinaryValue.mimetype` has no `Value::Binary` equivalent.
- `_prepare_environment` recordset-valued defaults (ir_qweb.py:1377-1379,
  1392: `user_id`/`res_company`/`company`/`env`) and
  `request`/`quote_plus`/`keep_query` (ir_qweb.py:1380, 1384, 1394 — unit
  http-core), the `json` encoder value (1383) and `image_data_uri` bound
  method (1388), `floor`/`ceil` (1390-1391 — not in the safe_eval builtin
  whitelist). Each panics only when a template actually uses it
  (`todo_value` / `or_insert_with`).
- `keep_query` (ir_qweb.py:511) — needs `odoo.http.request`.

## Dropped (no Rust equivalent needed)
- `_SAFE_QWEB_OPCODES` / `assert_valid_codeobj` opcode whitelist — the Rust
  safe_eval grammar accepts exactly that whitelist; `_compile_expr` validates
  by parsing the generated expression with it. Known gap: a bare generator
  expression as a call argument (`sum(x for x in ...)`) is not in the parser
  grammar yet (unit tools-c) — see `test_compile_expr_genexp_gap`.
- `token.QWEB = token.NT_OFFSET - 1` hack — internal to the tokenizer.
- `unsafe_eval = eval` — Rust cannot eval the generated Python; the compiled
  functions are kept as generated source (`TemplateFunction`).
- `_MONITORING_BUILTINS` in `ALLOWED_KEYWORD` — internal markers of the
  unsafe-policy machinery.
- the `safe_eval.unsafe_policy()` CALL_ID rewriting branch of `_compile_expr`
  — the Rust safe_eval does not instrument calls.
- the profiling thread state (`profiler_params`/`qweb_hooks`) of `_render` —
  the port reads no thread state; `options['profile']` is not force-set.
- `QwebJSON` as a json.JSONEncoder subclass — replaced by `qweb_json_dumps`
  over `Value::to_json` (`default=str` semantics are the `to_json` lowering).
- `pprint.pformat(indent=4)` multi-line shape of `template_options` in the
  generated code — one-line dict literal (cosmetic code text only).

## Deviations from the Python behaviour
- Compiled template functions are *generated source* (`TemplateFunction::Source`,
  `NotFound` for `not_found_template`) instead of live generator functions —
  Rust has no eval; the engine executes them later.
- `_generate_code_cached` always regenerates: the registry-side
  `_template_code__` LRU (orm/registry.py:349) has no Rust counterpart, and
  the Python memo key hashes the etree by identity (per-object), so the memo
  was mostly a no-op anyway; the method-level `ormcache('templates')` remains.
- `_generate_code` catches every `_get_template` failure on the not-found
  path (Python catches only ValueError/UserError); the `error.context['view']`
  detail of the python exception has no `OdooError` counterpart; the captured
  traceback text stays empty.
- `_prepare_environment`: `debug` is always `''` (the ORM layer cannot read
  the HTTP request; outside a request Python uses `''` too); the `values`
  mutation is not written back through the registered method (the engine
  calls the free function directly).
- `_get_template`/`_preload_trees` travel the tree as serialized xml
  (`XmlTree` is not `Send` across an await; etrees cannot ride `Value`); the
  etree-input branch of `_get_template` is engine-internal, an inline xml
  string raises the Python's ValueError message.
- Tests: `test_compile_expr` of `test_ir_qweb.py` compiles each expression and
  executes it; the Rust port evaluates the generated code with the safe_eval
  interpreter (same statement `values['result'] = <namespace>`). The `fn`
  lambda fixtures are defined inside the evaluated program. Python sets are
  deduplicated arrays in the evaluator. `sum(...)`/`list(...)` genexp cases
  assert the parser gap (`test_compile_expr_genexp_gap`) instead of the value.

## Dependencies added
- none (uses the crate's existing `odoo`, `odoo-tools`, `odoo-orm`, `regex`,
  `serde_json`, `chrono`; the unit crate has no `indexmap`/`once_cell`, so the
  ordered maps are `Vec` pairs and `std::sync::LazyLock` is used).

## For the integrator
- `MOVABLE_BRANDING` (helpers.rs) is duplicated from `ir_ui_view.py:33`
  (unit base-ir-ui-view) because the unit cannot see that module; import it
  from there when merging.
- unit tools-c: the safe_eval parser needs generator expressions as call
  arguments (`sum(x for x in ...)`, `list(x for x in ...)`) — the generated
  QWeb code fails the compile-time validation today
  (`test_compile_expr_genexp_gap`); the interpreter needs `math.floor`/
  `math.ceil` builtins for `_prepare_environment`.
- base-ir-qweb-render: its skeleton header claims `ir_qweb.py` L499-693, but
  the unit table assigns L1-1716 to this unit — the helper classes
  (`QWebError`, `QWebErrorInfo`, `QwebCallParameters`, `QwebStackFrame`,
  `QwebContent`, `QwebJSON`) and the module helpers are implemented here
  (`helpers.rs`); do not add a second copy.
- base-ir-qweb-2 consumes this unit's `compiler` (CompileContext,
  `_append_text`/`_flush_text`/`_is_static_node`/...), `helpers`
  (`VOID_ELEMENTS`, `Process`, ...), `pyexpr` (`_compile_expr`,
  `_compile_to_str`) and `engine::generate_code_value` — the submodules are
  `pub` for that; the `element_xml`/`document` split of `_get_template_value`
  (trees travel serialized) is what `_compile_root` will receive.
- The submodules of `ir_qweb.rs` need explicit `#[path = "ir_qweb/..."]`
  attributes (already in place) — plain `mod x;` resolves next to `models/`,
  not inside `ir_qweb/`, when the file is loaded through `#[path]`.


## Integration pass (base-integration)
Integration pass: this unit's CompileContext was replaced by the canonical `ir_qweb_2` one (re-exported from compiler.rs); `_generate_code` calls `ir_qweb_2::compile_root` (ir_qweb.py:1186). The duplicated constants are still duplicated (optional cleanup).
