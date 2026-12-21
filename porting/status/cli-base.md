# cli-base
- Crate: odoo-service (unit crate: unit-cli-base)
- Source: odoo/cli/command.py, help.py, server.py, start.py, cloc.py, deploy.py, duplicate.py, neutralize.py
- Status: complete for this unit's files (every symbol of the 8 Python files
  has a Rust home; the bodies that need other units' modules are `todo!()`,
  listed below). 37 `#[test]`s pass, zero warnings (`u.cmd cli-base test`).

## Contract (designed here, used by all cli commands)
- Every command module exports `pub async fn run(args: Vec<String>) -> i32`
  (the Python `Command.run(args)`), returning the code of the `sys.exit` the
  Python source raises (0 / 1 / 2). `cli_command::main(args: Vec<String>) ->
  i32` is the `odoo/cli/command.py::main()` dispatch, matching the existing
  call in `crates/core/odoo-server/src/main.rs` (`let code =
  odoo_service::cli_command::main(std::env::args().collect()).await;
  std::process::exit(code);` — args include argv[0], the returned i32 is the
  exit code).
- `Command` in cli_command.rs is the static stand-in for the Python
  subclasses: `{ name, description (the class docstring's first line), run:
  fn(Vec<String>) -> Pin<Box<dyn Future<Output = i32> + Send>> }`.
- `COMMANDS` lists all 14 commands of `odoo/cli/` in `load_internal_commands()`
  order (directory listing): cloc, db, deploy, duplicate, help, i18n, module,
  neutralize, obfuscate, scaffold, server, shell, start, upgrade_code. The 7
  commands of the other units sit in the table with `run_todo(...)` bodies
  (fail loudly if invoked before integration).
- The per-command `argparse` of the Python source is replaced by the private
  minimal parser in cli_command.rs: `ArgSpec` (+ `ArgAction`
  Store/Append/Count/StoreTrue), `Namespace`, `parse_known_args`,
  `parse_args` (strict → error, caller exits 2), `format_help`
  (argparse-shaped usage/option columns). Unknown args are collected in order
  into `Namespace::unknown`, which the commands forward to the config parser
  exactly like Python's `parse_known_args`. The shared server options stay in
  `odoo::config` (optparse port); commands call `crate::cli_command::parse_config`
  (see Deviations for the `--addons-path` persistence).
- `odoo.cli.COMMAND` is `cli_command::COMMAND` (a `OnceLock<String>`, read by
  nothing in this unit yet).

## Ported
- cli_command.rs: `COMMAND_NAME_RE`/`is_valid_name`, `PROG_NAME`/`prog_name`,
  `Command`, `COMMANDS`, `find_command`, `main()` (the `--addons-path=`
  pre-parse, command split, `-h`→help, default `server`, unknown-command
  exit 1), `split_command_args`, `parse_config` wrapper, `prog_for`,
  `abspath` (the `os.path.abspath` stand-in shared by start/deploy), the
  minimal argparse, 18 tests.
- cli_help.rs: `Help.template`/`render_help` (sorted, padded command list,
  release version), `run`; 2 tests.
- cli_server.rs: `check_root_user`, `check_postgres_user`, `report_configuration`
  (+ testable `database_location`), `rm_pid_file`, `setup_pid_file`,
  `main()` (parse_config → checks → db auto-creation loop → pidfile →
  `start_server` todo), `Server.run`; 2 tests.
- cli_start.rs: `get_module_list`, `is_path_in_module`, `expand_user`,
  `expand_vars`, `abspath_expand`, `without_path_options` (the `to_remove`
  closure), `run` (VIRTUAL_ENV, module-dir detection, `--addons-path` append,
  `-d` default from the dir name, `--db-filter`, `--path`/`-p` stripping →
  `cli_server::main`), specs; 5 tests.
- cli_cloc.rs: description, specs, `run` (parse + `['--no-http']`, help on no
  `-d`/`-p`, `,` check, `config.parse_config(['-d', db] + unknown)`,
  `Cloc::count_database` (odoo-tools), `count_path`, `report`); 4 tests.
- cli_deploy.rs: `Deploy` (two reqwest clients: redirecting POST / no-redirect
  GET, `danger_accept_invalid_certs(!verify_ssl)`), `deploy_module`
  (try/finally unlink), `login_upload_module` (GET /web/login?db=, multipart
  POST to /base_import_module/login_upload, 404 message, raise_for_status),
  `zip_module` (temp name, os.walk order, arcname relative to the container),
  `temp_zip_file` (mktemp), `collect_files`, specs, `run` (help on no args,
  strict parse, https:// prefixing, ERROR: exit 1); 3 tests.
- cli_duplicate.rs: DEFAULT_FACTOR/SEPARATOR/MODELS, specs, `single_char_code`
  (ord), `model_factors` (int parsing, last-factor propagation, dedup),
  `run` (pre-parse, `parse_config(unknown + ['--no-http'])`, multiple-db
  check), `duplicate_environment` todo; 3 tests.
- cli_neutralize.rs: specs, `check_dbnames` (no `-d` → error log + 1; several
  `-d` → 1), `neutralize` (real `sql_db::db_connect(dbname, false, false)` +
  `cursor(None)`, neutralize branches todo), `run` (parse, Starting log,
  critical log + exit 1 on error); 2 tests.

## Not ported (todo!() in code)
- cli_command.rs: `db`, `i18n`, `module`, `obfuscate`, `scaffold`, `shell`,
  `upgrade_code` entries of COMMANDS — ported by units cli-db / cli-dev
  (command.py:139).
- cli_server.rs `create_empty_database_and_enable_base` — uses
  `odoo.modules.db._create_empty_database` + DatabaseExists +
  InsufficientPrivilege (unit modules-db) (server.py:99-111); when wired,
  match the two error kinds (DatabaseExists = pass; InsufficientPrivilege =
  info log) and push `"base"` into `config.init` on success.
- cli_server.rs `start_server` — uses `odoo.service.server.start` (unit
  service-server) (server.py:116); takes `(preload: Option<Vec<String>>,
  stop: bool) -> i32`.
- cli_start.rs `create_empty_database_and_enable_base` — uses
  `odoo.modules.db._create_empty_database` (unit modules-db) (start.py:55);
  DatabaseExists is a pass, any other error exits 1 with "Could not create
  database `%s`. (%s)" (already written at the call site).
- cli_duplicate.rs `duplicate_environment` — uses `Registry(dbname)` +
  `api.Environment(cr, SUPERUSER_ID, {'active_test': False})` and the
  `Duplicate.duplicate` classmethod (env.get(name), `_transient`/`_abstract`
  filter, `duplicate_models`, `env.flush_all`) (duplicate.py:58-75; units
  modules-loading / orm-*); `odoo_tools::duplicate::duplicate_models(cr, env,
  model_factors, separator_code)` is already there.
- cli_neutralize.rs `neutralize` branches — `--stdout`: `odoo.modules.neutralize`
  `get_installed_modules` / `get_neutralization_queries` then
  BEGIN/query/COMMIT printing (neutralize.py:40-48); apply branch:
  `neutralize_database(cursor)` (neutralize.py:50) — unit modules-graph. The
  `db_connect`/cursor are real.

## Dropped (no Rust equivalent needed)
- `load_internal_commands()` / `load_addons_commands()` / the `__import__`
  machinery of command.py (58-91) — commands are a compile-time table; addon
  `cli/` scripts cannot be dynamically loaded in Rust (see For the
  integrator).
- `Command.__init_subclass__` registration, `_parser` property, `prog`
  property mutability (`config.parser.prog = self.prog`) — static table +
  `prog_for()`; there is no parser object to rename.
- `MAX_PY_VERSION` warning in report_configuration (server.py:67-71) — there
  is no Python runtime to check.
- `atexit.register(rm_pid_file, pid)` of setup_pid_file (server.py:90) — no
  atexit hook in Rust; the pidfile is written but not removed on exit.
- `argparse` abbreviation of long options (`--dat` → `--database`),
  negative-number option handling beyond values, per-option metavar names in
  format_help — the minimal parser matches the exact option names the
  commands declare.

## Deviations from the Python behaviour
- `run` entry points return the exit code instead of raising `sys.exit` /
  calling `std::process::exit` themselves; cli_command::main returns it and
  the binary exits. Messages that Python sends through `sys.exit(msg)`
  (stderr + code 1) and argparse errors (usage + code 2) map to eprintln +
  1/2 at the call sites.
- `--addons-path` persistence: Python's ConfigManager keeps the first parse's
  addons_path across `command.main`'s two parses (tools/config.py:680); the
  Rust `odoo::config::parse_config` builds a fresh Config, so
  cli_command::main saves the pre-parsed path (PRE_PARSED_ADDONS_PATH) and
  `cli_command::parse_config` re-applies it when the second parse left
  addons_path empty. cli-db/cli-dev commands should call
  `crate::cli_command::parse_config` too.
- deploy: the zipped module is read into memory for the multipart upload
  (reqwest has no blocking/reader Part in this feature set); the zip arcnames
  use `/` separators (Python wrote os.sep, producing leading `\` entries on
  Windows); the temp zip name is `tmp<pid><nanos>.zip` (tempfile.mktemp is
  deprecated in Python anyway).
- cloc -p count_path errors exit 1 with the message on stderr (Python: an
  uncaught exception traceback, exit 1).
- duplicate: a non-integer `--factors` item prints `invalid literal for
  int() with base 10: '...'` and exits 1 (Python: uncaught ValueError
  traceback); `ord(separator)` failure prints "Separator must be a single
  Unicode character." and exits 1 (Python: uncaught ValueError traceback).
- neutralize `_logger.critical` maps to `log::error!` (the log crate's maximum).
- start: `get_module_list` sorts its result (glob has no defined order);
  `is_path_in_module` checks for the manifest file on the literal path, while
  Python's `Manifest._from_path` goes through `tools.file_open` (addons-path
  lookup) — same result for a local dir, and it avoids the modules unit.
- server `check_root_user` reads the uid from `/proc/self` (Linux); on other
  platforms (incl. Windows) no warning is printed. `report_configuration`
  logs `config.addons_path` where Python logs `odoo.addons.__path__` (the
  initialized sys.path is the modules unit's) and `{:?}`-formats the lists.
- The argparse-style help output (usage line, option columns) is a close
  rendering, not byte-identical to argparse (no text wrapping).
- The optional positional of deploy (`url`) is filled by the first free slot,
  not only from the last run of consecutive non-option arguments as argparse
  does.

## Dependencies added
- none (odoo, odoo-tools, tokio, futures, reqwest, zip, indexmap, regex,
  once_cell, log — all already in crates/core/odoo-service/Cargo.toml).

## For the integrator
- The 7 `run_todo` entries of COMMANDS (db, i18n, module, obfuscate, scaffold,
  shell, upgrade_code) must point to `crate::cli_db::run` / `crate::cli_i18n::run`
  / … once units cli-db and cli-dev land (grep `run_todo(` in cli_command.rs).
- cli-db / cli-dev commands should parse the configuration through
  `crate::cli_command::parse_config` (not `odoo::config::parse_config`
  directly) to keep the `--addons-path` pre-parse of command.py::main.
- `crate::cli_server::main`/`run` and `crate::cli_start::run` become fully
  functional when modules-db (`_create_empty_database`) and service-server
  (`server.start`) replace their todos; the DatabaseExists /
  InsufficientPrivilege match at server.py:99-111 needs the modules-db error
  type.
- cli_duplicate needs `Registry`/`Environment` to replace
  `duplicate_environment`; wire `odoo_tools::duplicate::duplicate_models` with
  a `DuplicateEnv` impl from the ORM.
- cli_neutralize needs modules-graph's `get_installed_modules` /
  `get_neutralization_queries` / `neutralize_database`.
- `cli_command::COMMAND` (odoo.cli.COMMAND) is written by main() but not read
  anywhere yet; tests/common.py's `COMMAND in ('server', 'start')` shortcut
  (tests unit) may want it.
- Help output and per-command parsers of cli-db / cli-dev will need the same
  minimal-argparse approach (cli_command::{ArgSpec, parse_known_args,
  parse_args, format_help} are pub).
