# base-config
- Crate: odoo
- Source: `tools/config.py`, `logging.py`, `netsvc.py`, `init.py`
- Status: complete (3 `todo!()` gaps, all logged below)

## Ported
- `src/config/options.rs`: the option table of `_build_cli` (all 90+ options
  with short/long opts, types, actions, `my_default`, env names, loadable/
  exportable flags, PosixOnly flags, help texts), the option type checkers
  (`_check_bool`, `_check_comma`, `_check_path`, `_check_without_demo`,
  `_check_addons_path`, `_check_upgrade_path`, `_check_scripts`, int/float/
  choice), formatters (`format_with`), `_normalize` (expandvars/expanduser/
  abspath/realpath/normcase), the `appdirs` ports (user/site data & config
  dirs), the `config`/`data_dir` defaults of `_load_default_options`, the
  buffered `_log`/`_warn`/`_flush_log_and_warn_entries` helpers, prefix
  matching (`_match_abbrev` + `OdooOptionParser._match_long_opt`).
- `src/config/cli.rs`: an optparse-compatible parser — `--name=value` /
  `--name value`, short options and bundling (`-p8070`), `store_true` /
  `store_false` / `append` / `append_const`, the `nargs='?'` preprocessing of
  `_parse_config` (bare `--without-demo`), `--` separator, `parser.error`
  messages ("no such option", "ambiguous option", "requires an argument",
  "does not take a value", "unrecognized parameters").
- `src/config/mod.rs`: the `configmanager` — `Config` struct with every
  Odoo 20 option as a typed field (+ legacy fields kept for API compat),
  defaults (`_load_default_options` incl. appdirs data_dir and rcfile),
  `set`/`get`/`has`/`parse`/`format`, `_load_env_options` (ODOO_* and PG*
  variables, generated `ODOO_<DEST>` names), `_load_file_options` (ini
  `[options]`, `without_demo`→`with_demo` mapping, `'False'` skip, unknown
  options kept as-is), `parse_config`/`_parse_config` (precedence file < env
  < cli, `-c` readability check, `--save`), `_postprocess_options`
  (exclusive/dependant checks, server-wide modules, log_handler dedup
  `_deduplicate_loggers`, init/update as ordered sets, empty
  db_replica_host, `dev=all`, test-file→test-tags, `test_enable`,
  `stop_after_init`), `_warn_deprecated_options` + `_get_sources`,
  `load_color_options` (NO_COLOR/FORCE_COLOR/ODOO_PY_COLORS, `[colors]`
  section), `save`/`save_file` (`[options]` + `[colors]`, chmod 0600 on new
  files, the Python stderr messages), `root_path`/`addons_base_dir`/
  `addons_community_dir`/`addons_data_dir`/`session_dir`/`filestore`,
  `set_admin_password`/`verify_admin_password` (`crypt_context`:
  pbkdf2_sha512 with 600000 rounds, passlib format, deprecated `plaintext`
  re-hashed), `http_socket_activation`, `max_http_threads`, `has_db_replica`,
  globals `config`/`set_config`/`update_config`/`parse_config` (which also
  runs `netsvc.init_logger`, `load_color_options`, `_warn_deprecated_options`
  and `_flush_log_and_warn_entries`, like Python's `parse_config`).
- `src/logging.rs`: the color constants (`BLACK`..`DEFAULT`, `HI_*`,
  `RESET_SEQ`, `COLOR_SEQ`, `BOLD_SEQ`, `COLOR_PATTERN`,
  `TRUE_COLOR_PATTERN`, `LEVEL_COLOR_MAPPING`, `PID_COLORS`),
  `ColoredPercentStyle`, `Formatter` (Odoo's default format + `formatTime`
  with `,mmm`), `ColoredFormatter`, `JSONFormatter` (incl.
  `_get_default_record_keys`, `DEFAULT_IMPLICIT_RECORD_KEYS`,
  `DEFAULT_IGNORED_RECORD_KEYS`), `PostgreSQLHandler` (structure, level
  filter, message/levelname formatting), `Logger` (kept from the previous
  port), `with_dbname`/`with_dbname_sync`.
- `src/netsvc.rs`: `LogRecord` (all `logging.LogRecord` attributes modelled:
  name/levelno/levelname/msg/message/args/exc_info/exc_text/stack_info/
  pathname/filename/module/lineno/funcName/created/msecs/relativeCreated/
  thread/threadName/thread_native/process/processName/taskName/dbname/test),
  `init_logger` (stderr `ColoredFormatter`, logfile FileHandler with dir
  creation, per-logger levels from `DEFAULT_LOG_CONFIGURATION` +
  `PSEUDOCONFIG_MAPPER` + `log_handler`, root level, `log_db` →
  `PostgreSQLHandler` with `int(db_levels.get(log_db_level, ...))`),
  `showwarning_with_traceback`, `DEFAULT_LOG_CONFIGURATION`,
  `PSEUDOCONFIG_MAPPER`.
- `src/init.rs` (new, `pub mod init;` added to `lib.rs`): the `odoo.Command`
  and `odoo.SUPERUSER_ID` namespace shortcuts.
- Tests: `src/config/options.rs` (7), `src/config/cli.rs` (6), `src/config/mod.rs`
  (18), `src/logging.rs` (9), `src/netsvc.rs` (5), plus
  `tests/config_cli.rs` (6 integration tests over the public API).

## Not ported (todo!() in code)
- `PostgreSQLHandler.emit` — logging.py:41: the final `INSERT INTO
  ir_logging` needs a synchronous DB write (sql_db is async) and
  `tools.mute_logger` (unit tools); the structure, level filter and message
  formatting are implemented, `emit` panics with a TODO when reached.
  `PostgreSQLHandler.__init__`'s information_schema probe for the
  `metadata` column is part of the same gap (`_support_metadata` stays
  false). Reachable only when `--log-db` is set.
- `init_logger` `--syslog` branch — netsvc.py:112: NTEventLogHandler /
  SysLogHandler need platform syslog APIs. Reachable only with `--syslog`.
- `init_logger` `--log-config` branch — netsvc.py:94: `dictConfig` (JSON/TOML
  logging configuration) has no log-crate equivalent. Reachable only with
  `--log-config`.

## Dropped (no Rust equivalent needed)
- Help/usage printing of optparse (`--help`/`--version` print+exit) — the
  `odoo.cli` unit's job; the parser accepts and ignores them. Help texts are
  kept verbatim in the option table for that unit.
- Python warnings machinery (`logging.captureWarnings`,
  `warnings.simplefilter`/`filterwarnings` and the long ignore lists of
  `init_logger`, the `warnings.showwarning` replacement, `warnings.warn_*`
  calls) — no warnings system in Rust; `showwarning_with_traceback` keeps
  the signature and the `IGNORE` check and emits through `log::warn!` (the
  traceback-frame filtering is not portable). `configmanager._warn` likewise
  logs instead of warning.
- `LogRecord` freezegun handling (`time.time.__call__ != real_time`) and the
  `modules.module.current_test` metadata — Python test machinery. The
  `current_test` call site is a `TODO(port)` comment (netsvc.rs:160) instead
  of a `todo!()` because LogRecord is built for *every* log line and a panic
  there would make logging unusable; `test` stays `None` until the modules
  unit provides it.
- `odoo.init.py` interpreter checks (`sys.flags.optimize`, Python version
  assert), `gc.set_threshold`/`gc_set_timing`, `_monkeypatches.patch_init` —
  Python interpreter machinery (see `src/init.rs`).
- `odoo._`/`odoo._lt` shortcuts — they live in odoo-tools (`tools/translate.py`),
  a crate above this one; noted in `src/init.rs`.
- ConfigParser duplicate-option strictness (Python raises
  DuplicateOptionError; rust-ini keeps the last value) and the Python
  crash on `log_handler` entries without `:` in `_deduplicate_loggers` and
  `save()`'s `parser.error` exiting the process (the port returns
  `OdooError`).

## Deviations from the Python behaviour
- `parse_config`/`parse_args` now start every parse from the built-in
  defaults (like Python, where each `_parse_config` rebuilds all sources);
  only `--addons-path` is carried over between parses (odoo.cli.command
  parses twice). The previous port applied args incrementally to the current
  global state. Repeated `-d`/`-i`/`-u` now *replace* the value (optparse
  `store`), they do not accumulate; the old unit test
  `config::tests::command_line_overrides` was updated accordingly.
- Unknown command-line arguments are an error ("unrecognized parameters"),
  like Python; the previous port silently ignored positionals. Short
  `--workers`/`--limit-time-cpu`/... are rejected on Windows (PosixOnlyOption).
- Field type changes to match `tools/config.py`: `log_handler` is now
  `Vec<String>` (was `String`), `import_partial` is now `Option<String>`
  (was `bool`), `db_system` defaults to `Some("postgres")` (was `None`),
  `db_app_name` defaults to `"odoo-{pid}"`, `server_wide_modules` defaults
  to `["base", "rpc", "web"]`, `limit_request` to 65536, `http_interface` to
  `"127.0.0.1"`, `test_tags` to `""` (was `"+standard"`; Odoo 20 derives
  `test_enable` from non-empty `test_tags`), `config_file` defaults to the
  default rcfile (was `None`), `db_name` is `Some([])`-vs-`None` like before.
  `Config::default` values now equal the Python `my_default`s.
- `default_data_dir()` now ports `appdirs.user_data_dir('Odoo', 'OpenERP
  S.A.')`: `%LOCALAPPDATA%\OpenERP S.A.\Odoo` on Windows (was
  `%APPDATA%\Odoo`), `~/.local/share/Odoo` on Linux,
  `~/Library/Application Support/Odoo` on macOS. The default rcfile is the
  appdirs user/site config dir's `odoo.conf` (with the `~/.odoorc` /
  `~/.openerp_serverrc` / exe-dir fallbacks of `_load_default_options`).
- `_normalize` = normcase(realpath(abspath(expanduser(expandvars(...))))):
  on Windows paths are lower-cased (like `normcase`), so every path option
  reads back normalized; `root_path()` uses the running executable's
  directory (no `__file__` in Rust).
- `verify_admin_password` re-hashes stored *plaintext* values
  (deprecated scheme) like `verify_and_update`; an unidentifiable stored
  hash refuses authentication instead of raising (passlib raises
  UnknownHashError).
- `set_admin_password`/`verify_admin_password` mutate `&mut self` (call them
  through `update_config`); Python mutates the singleton in place.
- `save_file(path)` keeps its pre-existing signature but now writes the
  same selection as Python's `save()` (file-exportable options always,
  file-loadable ones when non-default); `to_entries()` returns that save
  section (sorted), so it contains more lines than before.
- Legacy compat keys accepted by `Config::set` that Odoo 20 would warn about
  as unknown config-file keys: `db_filter` (→`dbfilter`), `language`
  (→`load_language`), `i18n_overwrite` (→`overwrite_existing_translations`),
  `geoip_database`/`geoip_db` (→`geoip_city_db`), `database`, `db_names`,
  `port`, `xmlrpc_port`, `xmlrpc`, `xmlrpc_interface`, `longpolling_port`,
  `server_wide_module`, plus the legacy fields `gevent_enable`,
  `gevent_interface`, `db_replica_sslmode`, `db_replica_user`,
  `db_replica_password`, `log_request`, `colors_sql`, `translate_modules`,
  `i18n_export`, `i18n_import`, `without_demo` (list), `websocket_write_limit`,
  `shell_interface` — kept for the units already reading them; they are not
  exported by `save` unless non-default.
- `db_replica_host=""` is stored as `Some("")` (so `_postprocess_options`
  sees the 18.0-style empty replica host); all other string options store
  `None` for empty values. `db_replica_host` and `without_demo` (the legacy
  list) are kept in sync with `with_demo`.
- `logging`: the log line's dbname defaults to `'?'` (Python
  `getattr(thread, 'dbname', '?')`; the previous port printed an empty
  string) and the asctime uses Python's `,mmm` milliseconds. `thread`/
  `thread_native` are per-process sequence numbers (std exposes no native
  thread id). A `log_db_level` that is neither a level name nor a number
  defaults to INFO (Python raises).
- `parse_config` (the global fn) always sets up logging; Python's
  `setup_logging=None` DeprecationWarning does not apply (no default
  parameter), and `modules.module.initialize_sys_path()` is not called —
  it belongs to the modules unit.

## Dependencies added
- `glob = "0.3"` (explicit version, not in `[workspace.dependencies]`) —
  `--addons-path` glob patterns and `_is_upgrades_path`.
- `pbkdf2`, `sha2`, `rand` (all from `[workspace.dependencies]`) — the
  `crypt_context` port.

## For the integrator
- `crates/core/odoo/src/config.rs` became `crates/core/odoo/src/config/`
  (`mod.rs` + `options.rs` + `cli.rs`); `odoo::config::*` paths are unchanged.
- `Cargo.lock` (workspace root) gained the `glob` dependency with the crate's
  new deps.
- `parse_config` should end with `modules.module.initialize_sys_path()`
  (config.py:636) once the modules unit exists; `LogRecord.test` should be
  filled from `modules.module.current_test` (netsvc.py:37-39).
- `PostgreSQLHandler.emit`, `--syslog` and `--log-config` are `todo!()` —
  see the list above; wire `emit` to sql_db when a synchronous write path
  (or an async handler bridge) is decided.
- The `Config` fields whose type/default changed (list above) may affect
  units that read `log_handler`, `import_partial`, `test_tags` or the
  `without_demo` legacy list.
