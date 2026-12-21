# tools-g
- Crate: odoo-tools (unit crate `porting/tmp/units/tools-g`)
- Source: odoo/tools/api_key.py, business_data.py, sourcemap_generator.py,
  speedscope.py, cloc.py, duplicate.py, js_transpiler.py, profiler.py,
  _vendor/useragents.py, _vendor/send_file.py
- Status: partial (pure logic complete; the interpreter-hook-dependent
  collection points of profiler.py are `todo!()`, plus the documented gaps
  below)

## Ported
- api_key.rs: `new_api_key` (rand + hex), `is_api_key`, `is_readonly_api_key`,
  `is_readwrite_api_key`, the three constants; complete.
- business_data.rs: `mod10r`, `get_flag` (with the base-addon
  `NO_FLAG_COUNTRIES` data copied locally), `split_vat` (country-code
  extraction, excluded countries, clean/fallback paths; the stdnum step is a
  `todo!()`), `street_split` (the two `_ADDRESS_REGEXES` ported as
  hand-written matchers reproducing the Python engine's backtracking order —
  the patterns use lookaheads, a tempered token and a conditional group that
  the `regex` crate cannot express); tested against 27 outputs generated with
  the Python implementation.
- sourcemap_generator.rs: `SourceMapGenerator` (`_serialize_mappings`,
  `to_json`, `get_content` with the XSSI prefix, `add_source`,
  `set_file`), `base64vlq_encode`; complete (B64CHARS/SHIFT tests match the
  Python outputs).
- speedscope.rs: `Speedscope` (`add`, `convert_stack`, `add_output`,
  `add_memory_output`, `add_default`, `make`, `get_frame_id`,
  `stack_to_ids`, `process`), the reprlib `shorten` truncation (maxstring
  150) and a local Python-`repr` helper; the event sequences are validated
  against the Python implementation (run on the actual speedscope.py).
- cloc.rs: `Cloc` (`parse_xml`, `parse_py`, `parse_c_like`/`parse_js`/
  `parse_css`/`parse_scss`, `parse`, `book`, `count_path`, `report`,
  `report_as_dict`, all constants), a minimal `py_literal_eval` standing in
  for `ast.literal_eval` when reading manifests, a pathlib-style glob matcher
  for the exclusion patterns; `count_modules`/`count_customization`/
  `count_env`/`count_database` are `todo!()` (ORM + odoo.modules + SQL).
- duplicate.rs: `DuplicateField`/`DuplicateModel`/`DuplicateEnv` minimal
  traits, `SqlExpr` (a stand-in for `odoo.tools.sql.SQL`), 
  `get_field_variation_date`, `get_field_variation_char`, `DuplicateContext`
  (`ignore_indexes`/`ignore_fkey_constraints` as enter/exit pairs),
  `field_needs_variation` (+ the catalog `is_unique` query),
  `get_field_variation`, `fetch_last_id`, `duplicate_field`, `duplicate_model`,
  `Many2oneFieldWrapper`, `Many2manyModelWrapper`, `infer_many2many_model`,
  `duplicate_models` (with the Python `process` recursion and the
  InsufficientPrivilege retry loop); async fns on `odoo::sql_db::Cursor`.
- js_transpiler.rs: `transpile_javascript` and every `convert_*` helper,
  `url_to_module_path`, `wrap_with_odoo_define`, `relative_path_to_module_path`,
  `is_odoo_module`, `get_aliased_odoo_define_content`, `convert_as`,
  `remove_as`; eight full transpilation cases validated against the Python
  implementation (regex outputs are byte-identical).
- sourcemap_generator/profiler hand-off: `speedscope.rs` also owns the entry
  types the profiler produces (`CapturedFrame` = the
  `(filename, lineno, name, source line)` 4-tuple, `ProfileEntry`).
- profiler.rs: `_format_stack`, `make_session`, `real_time`, the
  `Collector` base (`add`, `push_entry`, `post_process`, `entries`,
  `summary`), `ProfilerShared`, `SQLCollector` (`hook` + `update_sample`
  closure + `summary` — the counting wrapper usable by odoo::sql_db),
  `PeriodicCollector` (interval clamping, freeze detection, `stop`), 
  `QwebTracker` (directive_info construction), `ExecutionContext`
  (thread-local exec context), `QwebCollector` (`hook`, events,
  `_get_directive_profiling_name`, `post_process` results accumulation),
  `CollectorKind` (the `_registry`/`make` registry), `Profiler` (constructor
  with defaults/params/limits, `entry_count`, `format_path`, `json`,
  `summary`, `_add_file_lines`), `Nested`.
- useragents.rs: `UserAgentParser` (the platforms/browsers tables compiled
  once, `_language_re`, `parse`), `UserAgent` (`new`, `from_environ`,
  `to_header`, `is_truthy`, `Display`/`Debug` as `__str__`/`__repr__`);
  validated against 15 Python outputs.
- send_file.rs: `send_file` returning a pure-data `SendFile`
  (`SendFileBody::File{offset,length}` / `Bytes` / `XSendFile`) with
  mimetype detection + charset, Content-Disposition (ascii + RFC 5987
  filename*), Content-Length, Last-Modified, Cache-Control/Expires, ETag
  (`adler32` of the path, mtime-size-check), and the full conditional
  machinery ported from werkzeug's http module: `make_conditional`,
  `process_range_request` (206/416), `is_resource_modified` (If-Range,
  If-None-Match weak / If-Match strong), `parse_range_header`,
  `parse_etags`, `parse_if_range_header`, `parse_date`, `http_date`,
  `quote_header_value`, `dump_options_header`, `url_quote`, and a
  `guess_type` subset of the stdlib mimetypes table.

## Not ported (todo!() in code)
- business_data.rs:62 — `split_vat` stdnum normalization:
  `get_cc_module(country, 'vat').compact(vat)` is a third-party validation
  library, not in the Odoo source (do not invent the rules).
- cloc.py:165 `count_modules` — uses odoo.modules.Manifest.for_addon and
  `env['ir.module.module']` (units modules-db / orm-*).
- cloc.py:183 `count_customization` — uses odoo.tools.sql.SQL and the ORM
  environment for ir.actions.server / ir.model.fields / ir.ui.view /
  ir.attachment (units tools-sql / orm-*).
- cloc.py:289 `count_env` — calls the two above.
- cloc.py:293 `count_database` — needs odoo.modules.registry.Registry and
  api.Environment (units modules-db / orm-*).
- profiler.py:26 `real_cpu_time` — no `time.thread_time` equivalent.
- profiler.py:33 `get_current_frame` — `sys._current_frames`/`sys._getframe`:
  no Python frames in Rust.
- profiler.py:43 `_get_stack_trace` — walks `frame.f_back`.
- profiler.py:56 `stack_size` — walks `frame.f_back`.
- profiler.py:69 `force_hook` — reads the thread `profile_hooks`.
- profiler.py:137 `Collector.add` — the frame capture
  (`get_current_frame`/`_get_stack_trace`); entries passed in complete go
  through `push_entry`.
- profiler.py:228 `PeriodicCollector.run` — the sampler thread needs the
  frame capture and `&mut self` from another thread.
- profiler.py:278 `PeriodicCollector.add` — `get_current_frame` +
  `frame.f_locals` dedup (the freeze-detection part before it is ported).
- profiler.py:300 `QwebTracker.new` — reads `cr.sql_log_count` (not on
  `odoo::sql_db::Cursor`).
- profiler.py:333/337 `QwebTracker.enter_directive` — `ExecutionContext.enter`
  (stack_size) and `cr.sql_log_count` (the directive_info construction before
  it is ported).
- profiler.py:344 `QwebTracker.leave_directive` — `cr.sql_log_count`.
- profiler.py:440 `QwebCollector.post_process` — `Collector.add` captures the
  current frame (the results/delay/query accumulation before it is ported).
- profiler.py:525 `Profiler.start` — `get_current_frame`/`_get_stack_trace`
  and thread attributes.
- profiler.py:559 `Profiler.end` — depends on the captured stacks; also needs
  tools.file_open (`_add_file_lines`) and the ir_profile INSERT.
- ~~profiler.py:625 `Collector.post_process`/`Profiler._add_file_lines` —
  `tools.file_open` (unit tools-a) to read the frame source lines.~~ —
  resolved by integration (tools-integration): both read the files through
  `crate::misc::file_open(filename, "r", &[".py"], &[])` into the filecache
  (`readlines()` semantics, terminators kept; every open failure caches
  `None` where Python catches `(ValueError, FileNotFoundError)`).

## Dropped (no Rust equivalent needed)
- profiler.py: the `real_datetime_now`/`real_time` freezegun un-patching
  (`real_time` is `SystemTime` here); `gc.disabling_gc` (no GC);
  `psutil.Process`/`memory_info` (the periodic collector's memory branch is
  a `todo!()`); the thread attributes (`exec_context`, `query_hooks`,
  `profile_hooks`, `qweb_hooks`, `dbname`, `profiler_params`) become
  constructor parameters / thread-locals; the sampler thread is not spawned
  (its capture point is a `todo!()`); `Collector._registry` class dict →
  `CollectorKind::make` match; `Profiler(db=...)` auto-detection from the
  thread dbname → `db: Option<String>`; `CollectorBase.entries()` passes a
  fresh file cache (unreachable in practice: post_process is a `todo!()`).
- send_file.py: `response_class` parameter (no Response type to build);
  `max_age` as a callable; the TextIOBase/BytesIO distinction (the source is
  a path or bytes); `RequestedRangeNotSatisfiable` is not raised —
  `send_file` returns a 416-shaped `SendFile` instead.
- cloc.py: `shutil.get_terminal_size` → the `COLUMNS` environment variable
  with the 80-column fallback.
- sourcemap_generator.py: the `lru_cache` memoization of `base64vlq_encode`.
- speedscope.py: `reprlib.Repr` → a local `shorten` implementing
  `repr_str` for strings only (the only use); the `context_per_name`
  parameter of `add_output` (never read by the Python code).
- useragents.py: `__nonzero__` → `is_truthy()`; the environ-dict constructor
  → `UserAgent::from_environ(&Object)`.
- duplicate.py: `Many2oneFieldWrapper._setup_attrs__` — the wrapper carries
  the defaults the algorithm reads (type many2one, store, column_type).

## Deviations from the Python behaviour
- business_data: `street_split` is a hand-written matcher (validated against
  27 Python-generated cases, including the backtracking order of the lazy
  street and the greedy separators); `mod10r` accepts ASCII digits only
  (Python `str.isdigit` also accepts unicode decimal digits); the
  `get_flag` country-code check uses `char::is_ascii_uppercase` (same
  semantics as `re.fullmatch(r'[A-Z]{2}')`).
- cloc: `parse_py` counts the lines carrying code outside comments and string
  literals instead of the start lines of the `ast` nodes (no Python parser in
  Rust; differs on closing-bracket lines and docstring continuations); the js
  block-comment `(?<!\\)` lookbehind is emulated by checking the preceding
  character; the exclusion globs are matched with a regex over '/'-normalized
  relative paths (pathlib.glob semantics: `*` stays in one directory, `**`
  crosses); `py_literal_eval` supports the literal subset (str/bytes with
  r/b/u prefixes and escapes, ints, floats, bools, None, list/tuple/set/dict);
  `report` returns the text instead of printing it.
- speedscope: the entries are typed structs (`CapturedFrame`/`ProfileEntry`)
  instead of dicts; the frame `line` keeps the mixed Python shapes ('' / int
  / None) as JSON values; the `exec_context` contexts are `Object`s
  (`Value::to_string()` in the `k=v` join); `SpeedscopeParams` carries the
  `**params` switches.
- profiler: `CollectorBase::add` treats `start == 0.0` as "'start' not in
  entry"; the limit-exceeded path sets `ProfilerShared.end_requested` instead
  of calling `profiler.end()`; `SQLCollector.hook` records the entry with an
  EMPTY call stack (no frame capture — the caller attaches one if needed),
  everything else (mogrify'd full query, start/time, update_sample closure)
  behaves like the Python hook; `Profiler.json()` reads the raw entries (the
  processed entries() are todo-poisoned) and an empty init_stack_trace before
  `start`; `Profiler.format_path` replaces `{time}`/`{len}`/`{desc}` literally
  (Python `str.format` would KeyError on other fields); the two qweb
  `@contextmanager`s become enter/exit method pairs and the
  `QwebCollector.post_process` retry logic lives where Python's generator
  re-yielded (see duplicate.rs for the same pattern); `QwebTracker` takes
  `execution_context_enabled`/`qweb_hooks` as constructor parameters (they
  were thread attributes); `real_cpu_time` is a `todo!()` (not a silent 0).
- duplicate: the `SQL` wrapper is a local `SqlExpr { Identifier, Raw }`
  rendering quoted identifiers (`odoo::sql_db::quote_identifier`); the models
  are keyed by `_name` in `duplicated`/`model_factors` and resolved through
  `DuplicateEnv`; `ignore_fkey_constraints`/`ignore_indexes` are
  enter/exit pairs with the InsufficientPrivilege retry loop written out in
  `process`; `get_directive_profiling_name` renders missing t-foreach/t-as as
  `None` (Python raises KeyError).
- send_file: the conditional-request helpers are ported from werkzeug 3.1.9
  (verified locally — the vendored target is werkzeug 2.2/2.3, whose
  `make_conditional` behaves the same on this path); `parse_date` handles the
  RFC 2822/850/asctime shapes and reads unknown time zones as UTC; `guess_type`
  is a table verified against Python 3.13 on this machine (the full stdlib
  database and the Windows-registry extras are not ported); the 416 response
  keeps the file body instead of the error page.
- js_transpiler: the `(?P=quote)` backreferences become three alternatives
  (one per quote character) with the same `[^"'`]+` inner classes;
  `convert_relative_require` replaces the exact `require("<path>")` text
  instead of rebuilding an un-escaped regex from it (equivalent for the
  paths without regex metacharacters, safer otherwise).

## Dependencies added
- none beyond the unit crate's list (rand, hex, chrono, indexmap, once_cell,
  regex, serde/serde_json, unicode-normalization, walkdir, tempfile, log were
  already declared).

## For the integrator
- profiler.py needs three things to unlock the todos: (1) ~~`tools.file_open`
  (unit tools-a) for `post_process`/`_add_file_lines`/`entries`~~ (resolved by
  integration — tools-integration; note `CollectorBase::entries()` still fills
  a fresh filecache per call, the collector does not hold the profiler's own
  cache); (2) a `sql_log_count` counter on
  `odoo::sql_db::Cursor` for `QwebTracker` and the qweb hook argument; (3) a
  thread-CPU-time equivalent for `real_cpu_time`. The sampler thread needs a
  thread-safe `PeriodicCollector::add` (Arc<Mutex>) once the frame capture
  exists; `Profiler.end` saves into `ir_profile` through `db_connect` — the
  INSERT can be rendered with `odoo_tools::sql::SQL` when that unit lands
  (the Python uses SQL + tuple params).
- duplicate.rs: the ORM must implement `DuplicateField` for its field
  definitions and `DuplicateModel` (+ `DuplicateEnv` for `env[name]` /
  the registry-by-table lookup) for its models; `SqlExpr` can then be
  replaced by `odoo_tools::sql::SQL`; `duplicate_models` takes model names +
  a `DuplicateEnv` (the Python takes `dict[Model, int]`).
- cloc.rs: `count_modules`/`count_customization`/`count_env`/
  `count_database` take an `&Value` placeholder for the ORM Environment —
  replace it with the real type and wire `odoo.modules.Manifest` +
  `odoo_tools::sql::SQL`; the manifest reading uses the local
  `py_literal_eval` (swap for a fuller parser if needed).
- business_data.rs: `split_vat` needs a VAT-validation crate (or the
  `partner_identifier_validation` unit) for the stdnum step; the
  `NO_FLAG_COUNTRIES` data should move to the base addon crate when it
  exists (it is odoo.addons.base.models.res_country data).
- js_transpiler.rs: `dependencies` is an `indexmap::IndexSet` — the same
  insertion-ordered set as `misc.collections.OrderedSet`; switch if desired.
  `speedscope::py_repr_str` is `pub(crate)` and shared with js_transpiler.
- send_file.rs: odoo-http converts `SendFile` to a response: stream
  `SendFileBody::File` from `offset` for `length` bytes (a 206 body), send
  `Bytes` as-is, hand `XSendFile` to the proxy server, drop the body for
  HEAD/304 responses, and render the 416 error page (the header set is
  complete).
- `crates/core/odoo-tools/Cargo.toml`: no change needed; no new dependencies
  were required.
- Scratch reference generators (Python copies of the source functions used to
  produce the test expectations) live outside the repo sources under
  `porting/tmp/pycheck/` (not part of any crate).
