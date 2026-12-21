# tools-a
- Crate: odoo-tools (files `src/misc.rs`, `src/misc/*`, `src/func.rs`, `src/facade.rs`)
- Source: `tools/misc.py`, `tools/func.py`, `tools/facade.py`
- Status: complete

## Ported
- misc.rs: module split into `misc/` submodules, all re-exported at `odoo_tools::misc::*`
- misc/paths.rs: `Sentinel`/`SENTINEL`, `real_time`, `exec_pg_environ`, `file_path`, `file_open`, `file_open_temporary_directory`; `normpath`/`normcase`/`abspath` helpers
- misc/iter.rs: `reverse_enumerate`, `partition`, `topological_sort`, `find_circular_dependency`, `merge_sequences`, `split_every(_with)`, `groupby`, `unique(_by)`, `submap`, `is_list_of`, `has_list_types`, `clean_context`, `replace_exceptions`, `ReversedIterable`
- misc/collections.rs: `OrderedSet`, `LastOrderedSet`, `Collector`, `StackMap`, `LazyDict`, `Callbacks`, `FrozenDict` (frozendict + `_HashDict` hash), `readonly_dict`, `ConstantMapping`, `DotDict`
- misc/lang.rs: format constants (`DEFAULT_SERVER_*_FORMAT`, `DATE_LENGTH`, `DATETIME_FORMATS_MAP`, `POSIX_TO_LDML`, `NON_BREAKING_SPACE`, `ROUNDING_UNIT_CHARS`), `html_escape`, `str2bool`, `human_size(_of_str)`, `remove_accents`, `Locale` + `babel_locale_parse`, `posix_to_ldml`, `LangInfo`, `CurrencyInfo`, `format_lang` (formatLang), `format_date`, `parse_date`, `format_datetime`, `format_time`, `_format_time_ago`, `format_decimalized_number/_amount`, `format_amount`, `format_duration`, `named_to_positional_printf` + `PrintfArgs`, LDML pattern formatter, strftime parser, `lang_format` (res.lang.format + `split`/`intersperse`), private `float_round` port
- misc/logging_helpers.rs: `Unquote` (unquote), `mute_logger`/`MuteLogger`/`with_muted_loggers`/`is_muted`, `lower_logging`/`LowerLogging`/`adjust_level`, `munge_message` (MungedTracebackLogRecord behaviour), `stripped_sys_argv(_from)`, `dumpstacks`, `exception_to_unicode`
- misc/hash.rs: `freehash`, `consteq(_str)`, `hmac` + `HashFunction`, `py_json_dumps` (Python `json.dumps`-compatible), `hash_sign` + `Expiration`, `verify_hash_signed`, `adler32` (zlib.adler32), `limited_field_access_token`, `verify_limited_field_access_token`
- misc/diff.rs: `get_diff` (LCS line diff + difflib-shaped HTML table + `handle_style` port), `diff_zip`
- func.rs: `conditional`, `filter_kwargs`, `Synchronized`/`locked` (synchronized), `frame_codeinfo`
- facade.rs: `Proxy<T>` (Deref delegation + Display forwarding)

## Not ported (todo!() in code)
- ~~find_in_path — uses `which.which` (misc.py:140, unit tools-b)~~ — resolved by integration (tools-integration): wired to `crate::which::which`, returns `OdooResult<PathBuf>`
- ~~find_pg_tool — uses `which.which` (misc.py:152, unit tools-b)~~ — resolved by integration (tools-integration): wired to `crate::which::which`
- get_lang — uses `env['res.lang']` / `env.context` / `env.user` (misc.py:1277, unit odoo-orm); callers pass the resolved `LangInfo`
- hmac_secret_from_env — uses `env['ir.config_parameter'].get_str('database.secret')` (misc.py:1811, unit odoo-orm); callers pass the secret bytes

## Dropped (no Rust equivalent needed)
- SKIPPED_ELEMENT_TYPES + lxml default parser configuration — lxml-specific; Rust XML handling (quick-xml/roxmltree) has its own parser
- Reverse — deprecated in Odoo 20; use `std::cmp::Reverse`
- `_HashDict` — folded into `FrozenDict`'s `Hash` impl (frozenset-of-(key, freehash) semantics)
- `MungedTracebackLogRecord` as a LogRecord subclass — `munge_message()` provides the observable behaviour (traceback header munging)
- func.py `classproperty`, `lazy_classproperty`, `reset_lazy_classproperties` — use associated functions / `static X: LazyLock<T>`; caches are reset explicitly (`OnceLock::take`)
- func.py `lazy` — use `std::sync::LazyLock` / `OnceLock`
- func.py `deprecated` — use the `#[deprecated]` attribute
- func.py `reset_cached_properties` — Rust structs have no attribute dict; cached values are explicit fields reset explicitly
- facade.py `ProxyAttr`, `ProxyFunc`, `ProxyMeta`, `__class__` faking, wrapper-metadata copying — no descriptor/metaclass machinery in Rust; the porting code defines explicit traits/wrapper structs for curated surfaces (note for odoo-orm: e.g. wrap cursors in a struct exposing only the intended methods)

## Deviations from the Python behaviour
- Lang/date formatting: no embedded CLDR (babel) database. `Locale` carries the `%x`/`%X` patterns `posix_to_ldml` needs (en_US defaults `MM/dd/yy` / `HH:mm:ss`); explicit `date_format`/`dt_format` args are LDML patterns rendered by the local LDML formatter with English month/day names; POSIX patterns go through chrono's strftime. `_format_time_ago` renders English approximations of `babel.format_timedelta`. `parse_date` understands ISO/server format plus the lang POSIX pattern (numeric + English names) instead of babel's locale patterns.
- The `(env, lang_code)` pairs of formatLang/format_date/format_datetime/format_time/format_amount become the resolved `LangInfo` (+ `CurrencyInfo`); `dp` in formatLang is the already-fetched decimal precision. Strings longer than the server date format are used as UTC (Python converts to the user's timezone via the env); `tz` defaults to `"UTC"` where Python used `env.user.tz`.
- `human_size`/`str2bool` keep Python semantics; `human_size` returns `Option<String>` (None = `False`).
- `formatLang`'s empty-string `value` sentinel is not representable; callers check before calling. `format_decimalized_*` use Python `%g`/`round()` semantics (private helpers).
- Private local `float_round` port (float_utils.py:72) used by `format_lang`/`CurrencyInfo::round` — integration must switch to `float_utils::float_round`.
- Hashing: `freehash`/`FrozenDict` hashes are Rust-computed (stable within this server), not CPython values; numeric hashing follows Python's `hash(1) == hash(True) == hash(1.0)`.
- Signed tokens are byte-compatible with Python (`py_json_dumps` mimics `json.dumps` defaults, urlsafe base64 unpadded). `verify_hash_signed` decodes strictly (Python's `b64decode(validate=False)` silently drops non-alphabet characters); malformed tokens return `Err` instead of mismatching.
- `limited_field_access_token` / `verify_limited_field_access_token` take `(record_name, record_id, field_name, secret)` instead of an ORM record (the caller extracts `_name`, `id`, `env(su=True)` secret); `ensure_one()` is the caller's duty.
- `mute_logger`/`lower_logging` maintain a process-wide registry (`is_muted`, `adjust_level`); suppression takes effect only if the logging backend (odoo::logging / netsvc) consults these hooks — the `log` crate has no mutable global handler registry.
- `dumpstacks` logs a backtrace of the current thread only (no other-thread frames, no greenlets); `stripped_sys_argv` reads option existence/arity from `odoo::config` + a small arity table instead of optparse.
- `file_path` takes the transaction's temp dirs as an explicit `temporary_paths` slice (the `env` argument) and searches all addons paths (no `sys.modules` loaded-module shortcut); `config.root_path` is read via `config.get("root_path")`, defaulting to the current directory. `file_open` returns a `std::fs::File` (bytes); text-mode UTF-8 forcing is the caller's decode step.
- `filter_kwargs` takes the accepted parameter names explicitly (`params`, `has_var_keyword`) — Rust cannot introspect signatures. `frame_codeinfo()` reports the immediate call site via `#[track_caller]`; the `back` parameter has no equivalent.
- get_diff: same DOM/CSS structure and `handle_style` port, but opcodes come from a plain LCS (no SequenceMatcher autojunk), changed lines are whole-line `diff_sub`/`diff_add` spans (no intra-line `diff_chg` word highlighting), and the output is not byte-identical to difflib.

## Dependencies added
- none beyond the crate's existing list (chrono, chrono-tz, indexmap, regex, once_cell, base64, sha1, sha2, hmac, hex, log, tempfile, unicode-normalization are already in `crates/core/odoo-tools/Cargo.toml`)

## For the integrator
- ~~Replace `todo!()` call sites: `find_in_path`/`find_pg_tool` → `which::which` (unit tools-b); `get_lang`/`hmac_secret_from_env` → ORM lookups (odoo-orm).~~ — find_in_path/find_pg_tool resolved by integration (tools-integration); get_lang/hmac_secret_from_env still pending the ORM.
- ~~Replace the private `float_round` in `misc/lang.rs` with `float_utils::float_round` (unit tools-d) and delete the local copy (`float_round`, `py_round`, `round_half_even`, `float_invert`, `INVERT_DICT`).~~ — resolved by integration (tools-integration): the local copy is deleted and `misc::RoundingMethod` re-exports `float_utils::RoundingMethod` (`round_half_even` stays: it is the Python-3 `round()` used by other formatters).
- `odoo::logging`/`netsvc` (base crate) should consult `misc::logging_helpers::{is_muted, adjust_level}` so `mute_logger`/`lower_logging` guards take effect on real log output.
- `misc.rs` declares its submodules with explicit `#[path = "misc/<name>.rs"]` so the unit scratch crates (which load `misc.rs` via `#[path]`) resolve them like the real crate does.
- Config option `root_path` is read through `config.get("root_path")`; if the base `Config` grows a modelled `root_path` field, switch to it.
- `misc::parse_date` (lang-aware, returns `Value`) is different from `odoo::value::parse_date` (ISO strings); Python's misc.parse_date maps to the former.
