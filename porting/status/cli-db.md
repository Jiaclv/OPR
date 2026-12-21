# cli-db
- Crate: odoo-service (unit crate: unit-cli-db)
- Source: odoo/cli/db.py, module.py, shell.py, scaffold.py
- Status: complete for this unit's files (every symbol of the 4 Python files
  has a Rust home; the bodies that need other units' modules are `todo!()`,
  listed below). 81 `#[test]`s pass, zero warnings (`u.cmd cli-db test`).

## Contract used
- `run(args: Vec<String>) -> i32` (the `Command.run` of the Python source,
  returning the `sys.exit` code: 0 / 1 / 2), private argparse through
  `cli_command::{ArgSpec, parse_args, parse_known_args, format_help, Namespace}`,
  configuration through `cli_command::parse_config` (keeps the
  `--addons-path` pre-parse). `cli_command.rs` untouched: the integrator
  replaces the four `run_todo(.., "cli-db", ..)` COMMANDS entries with
  `crate::cli_db::run` / `crate::cli_module::run` / `crate::cli_scaffold::run`
  / `crate::cli_shell::run`.

## Ported
- cli_db.rs: the `Db` command — the main-parser options (-c/-D/--addons-path/
  -r/-w/--pg_path/--db_host/--db_port/--db_sslmode), the six subparsers
  (init, load, dump, duplicate, rename, drop) with their own spec tables
  (`split_subcommand` finds the subcommand through the option values),
  `_DB_EXIST_ERROR_MESSAGE`, `_exit_if_exists` (db.exist/db.drop todos), the
  `Db.init/load/dump/duplicate/rename/drop` methods, the zipfile check of
  `load` (`bytes_are_zipfile`/`file_is_zipfile`, the CPython EOCD search),
  `urlparse_scheme` (the `urllib.parse.urlparse(...).scheme`, Windows-drive
  aware), the reqwest fetch with `timeout=10`, the `config.parse_config`
  arguments rebuilt from the main-parser values, the help texts (main parser
  with `subcommands:` section, the init epilog), 11 tests.
- cli_module.rs: the `Module` command — the five subparsers (install,
  upgrade, uninstall, force-demo, list) with `-c/-d/-D`, the install/
  uninstall/upgrade `-n/--dry-run`, `--outdated`, the `modules nargs='+'`
  positional (`positional_rest` reassembles the extra positional tokens),
  `MODULE_TO_CHANGE_DOMAIN`, `_get_zip_path` (Path.resolve stand-in),
  `_get_module_names`, `show_modules` (field reads through the calling
  convention), `_install`/`_upgrade`/`_uninstall`/`_force_demo`/`_list_modules`
  (`Registry.new` → cursor → `Environment::new(SUPERUSER_ID)`, `update_list`,
  `search`, `button_*` through `Records::call`; the `with cursor` block
  commits on success and closes, `Cursor.__exit__`), the
  `config['db_name']` single-database check ("Please provide a single
  database in the config file", exit 2), the install epilog, 9 tests.
- cli_shell.rs: the `Shell` command — `SUPPORTED_SHELLS`,
  `raise_keyboard_interrupt` + the tokio ctrl_c handler (the Python
  `signal.signal(SIGINT, ...)`; the flag replaces the interrupt, see
  Deviations), `Console` (`code.InteractiveConsole`: `locals`, `filename`,
  `runsource` = `safe_eval(mode='exec')` writing back into the locals;
  `interact` todo), `LocalVars` (the `local_vars` namespace:
  `openerp`/`odoo` module names, `env`, `self` = `env.user`,
  `__name__` for the piped-script branch, `sorted_entries()` is the tty
  listing), `extract_shell_options` (the `--shell-file`/`--shell-interface`
  option group, stored into the Config via `set()`), `init` (parse_config →
  report_configuration todo → server.start todo → SIGINT),
  `console` (non-tty exec todo; the tty listing; the shells_to_try loop —
  preferred_interface or the supported order), the ipython/ptpython/bpython/
  python interface methods (todos), `shell(dbname)` (`Registry(dbname)` =
  `Registry::get_or_new`, `context_get()` through `res.users`, the two
  rollbacks around the console, the commit-on-success `with` exit), `run`
  (the multiple-dbname `sys.exit`, exit 1), 6 tests.
- cli_scaffold.rs: the `Scaffold` command — the builtin templates embedded
  (`include_bytes!`), `snake`/`pascal` (the `(?<=[^A-Z])\B([A-Z])` rule
  spelled out — the regex crate has no lookbehind), `directory` (expanduser +
  expandvars + abspath, create, "{p} is not a directory"), `Template`
  (`template(identifier)`: builtin / directory / the `sys.exit` error;
  `files()` (sorted walk for determinism); `render_to` (the rendered path,
  relpath, the `.template` extension strip, `RENDER_EXTENSIONS`, the trailing
  newline), `render_template_string` (the jinja2 subset), `relpath`
  (cwd-anchored, like Python's), `splitext` (basename-only dots), `warn`,
  the run flow (no args or `-h/--help` → help exit 0; `-t` conversion error
  exit 1; argparse errors exit 2), the help with the epilog ("Built-in
  templates available are: default, theme"), 13 tests.

## Templates copied into the repository
`crates/core/odoo-service/src/cli_scaffold/templates/` (verbatim copies of
`odoo/cli/templates/`, embedded with `include_bytes!`, LF line endings):
- default/: `__init__.py.template`, `__manifest__.py.template`,
  `controllers/__init__.py.template`, `controllers/controllers.py.template`,
  `demo/demo.xml.template`, `models/__init__.py.template`,
  `models/models.py.template`, `security/ir.model.access.csv.template`,
  `views/templates.xml.template`, `views/views.xml.template`
- theme/: `__init__.py.template`, `__manifest__.py.template`,
  `demo/pages.xml.template`, `static/src/scss/custom.scss.template`,
  `views/options.xml.template`, `views/snippets.xml.template`

## Not ported (todo!() in code)
- cli_db.rs `_exit_if_exists` — `modules.db.exist` / `modules.db.drop`
  (db.py:27, db.py:29; unit modules-db).
- cli_db.rs `init` — `modules.db.create(db_name, demo, lang, user_login,
  user_password, country_code, phone)` (db.py:209; unit modules-db).
- cli_db.rs `load` — `modules.db.restore(db_name, dump_file, copy,
  neutralize_database)` (db.py:240; unit modules-db). The URL branch needs a
  temporary file: the fetched dump is a byte buffer while
  `odoo-modules::db::restore` takes a dump path.
- cli_db.rs `dump` — `modules.db.dump(database, stdout/file, backup_format,
  with_filestore)` (db.py:249, db.py:252; unit modules-db).
- cli_db.rs `duplicate` / `rename` / `drop` — `modules.db.duplicate` /
  `modules.db.rename` / `modules.db.drop` (db.py:261, db.py:269, db.py:275;
  unit modules-db).
- cli_db.rs `report_configuration` — `server.report_configuration`
  (db.py:203; unit cli-base).
- cli_module.rs `get_module_path` / `_get_module_names` —
  `modules.module.get_module_path` / `initialize_sys_path` (module.py:135,
  module.py:139; unit modules-graph).
- cli_module.rs `_install` — `Records.mapped("name")` (module.py:173; unit
  orm-records) and `ir.module.module._import_zipfile` (module.py:187; unit
  base-ir-model; `update_list`, `search`, `button_install`,
  `button_immediate_install` are real `Records::call` sites that need the
  base addon's model definitions).
- cli_module.rs `_upgrade` — `Records.filtered(...)` with the
  `parse_version(installed_version) > parse_version(latest_version)` predicate
  (module.py:199; unit orm-records; `odoo::parse_version` is available).
- cli_module.rs `_force_demo` — `modules.loading.force_demo(env)`
  (module.py:225; unit modules-loading).
- cli_shell.rs `Console::interact` — the REPL loop (shell.py:128; no Python
  interpreter / line editor in Rust; `safe_eval` cannot hold the
  `Environment`/`Records` of the namespace, so no safe_eval fallback loop was
  written).
- cli_shell.rs `console` non-tty branch — `exec(sys.stdin.read(),
  local_vars)` (shell.py:82; same reason as the REPL).
- cli_shell.rs `ipython` / `ptpython` / `bpython` — the three REPL interfaces
  (shell.py:107, shell.py:115, shell.py:119; do not exist in Rust).
- cli_shell.rs `report_configuration` — unit cli-base (shell.py:75).
- cli_shell.rs `start_server` — `service.server.start(preload=[], stop=True)`
  (shell.py:76; unit service-server).
- cli_scaffold.rs `render_template_string` — the jinja2 *statements*
  (`{%- set -%}`, `{% for %}`) and the *filters* (`|snake`, `|pascal`,
  `|format`) (scaffold.py:73-75; `odoo_tools::rendering_tools` covers the
  `{{ expression }}` subset only). This makes five templates of the `default`
  builtin fail loudly until the renderer is extended:
  `controllers/controllers.py.template`, `demo/demo.xml.template`,
  `models/models.py.template`, `security/ir.model.access.csv.template`,
  `views/views.xml.template` (the `default` `__init__.py`,
  `__manifest__.py`, `controllers/__init__.py`, `models/__init__.py`,
  `views/templates.xml` and the whole `theme` template render fine — tests
  assert their rendered bytes).

## Dropped (no Rust equivalent needed)
- `Console.__init__`'s readline/rlcompleter setup and the "readline or
  rlcompleter not available" message (shell.py:44-52) — there is no line
  editor.
- `Shell.init`'s `config.parser.prog = self.prog` (shell.py:60) — no parser
  object to rename (same drop as cli-base).
- The `Command`/`parser` argparse machinery per se — replaced by the minimal
  parser of cli_command (see Deviations for the subparser gap).

## Deviations from the Python behaviour
- Subcommands: argparse subparsers are modelled by splitting the command line
  at the first positional token (`split_subcommand`), skipping the values of
  the main-parser value options; per-subcommand `ArgSpec` tables parse the
  rest. `db init -h` prints the subparser help on stdout (exit 0), `db` alone
  prints the main help on stderr (exit 1, the `exit(parser.format_help())`),
  an unknown choice prints argparse's invalid-choice message (exit 2). The
  help is a close rendering: the metavar `MODULE` is rendered as `modules`,
  the usage line of `db` gains the `{init,...} ...` placeholder by
  post-processing, and a `-h` that is the dangling value of an option
  (`db --db_host -h`) prints the help where argparse errors.
- `nargs='+'` (`module install m1 m2`): the minimal parser leaves the extra
  positional tokens in `Namespace::unknown`; `positional_rest` reassembles
  them and errors on option-looking ones ("unrecognized arguments: ...").
- `load` positionals: argparse gives the *required* `dump_file` its argument
  first (the `nargs='?'` `database` only gets what is left); the minimal
  parser fills the declaration order, so `parse_load_args` moves a lone value
  (`load dump.zip` → dump_file).
- store_const options (`load --move` → `copy=False`, `dump --no-filestore` →
  `filestore=False`) are declared as flags with inverted reads.
- Subcommand action errors print the message on stderr and exit 1 (Python:
  an uncaught exception traceback, exit 1); config parse errors exit 2 like
  optparse's parser.error.
- `module -h install` prints the main help (argparse consumes `-h` with the
  main parser first).
- shell: `--shell-file`/`--shell-interface` are not in the Rust config option
  table, so `extract_shell_options` strips them from the args and stores them
  into the `Config` (`set()`: the custom map for `shell_file`, the legacy
  `shell_interface` field); `config.get()` reads them back like
  `config.options.get()`. The values are also threaded as function arguments
  (the legacy `shell_interface` field defaults to `"ipython"` where Python's
  option defaults to None).
- shell: the SIGINT handler records `KEYBOARD_INTERRUPT` (an AtomicBool)
  instead of raising `KeyboardInterrupt` into the main thread; the REPL is
  the one who would consume it.
- shell: `str(env)`/`str(env.user)` of the listing map to `Debug`/`Display`
  of the shim types; `'odoo'`/`'openerp'` list as `<module 'odoo'>` (there is
  no module object to inject). The `Console` fallback evaluates with
  `safe_eval(mode='exec')` over an `Object` namespace, so it can only hold
  `Value`-representable names — `runsource` returns the evaluation result or
  an error instead of Python's "more input needed" flag (no multi-line
  buffer).
- scaffold: the built-in templates are embedded (`include_bytes!`) instead of
  read from the Python source tree; `builtins()` maps to the static table and
  `os.listdir(builtins())` minus `base` to `builtin_template_names()`
  (there is no `base` directory in Odoo 20 either). The walk order is sorted
  (`os.walk` has no defined order); `relpath` anchors relative paths to the
  current directory like Python's; `expanduser` reads HOME/USERPROFILE and
  `expandvars` implements the Windows `%VAR%` form (cfg-gated POSIX `$VAR`
  variant included); `_get_zip_path`'s `Path.resolve()` is canonicalize with
  an abspath fallback.
- scaffold: the `-t/--template` conversion error prints the message and exits
  1 after the argument parse (Python exits 1 during `parse_args`, before the
  positional checks).

## Dependencies added
- none (odoo, odoo-tools, odoo-orm, tokio, futures, reqwest, zip, indexmap,
  once_cell, log — all already in crates/core/odoo-service/Cargo.toml). Note:
  `tempfile` is not a dependency, so the tests build their temp dirs with
  `std::env::temp_dir()` + a nanos suffix, like the cli-base tests do.

## For the integrator
- Replace the four `run_todo(.., "cli-db", ..)` entries of `COMMANDS` in
  cli_command.rs with `run_db`/`run_module`/`run_scaffold`/`run_shell` helpers
  boxing `crate::cli_db::run` / `crate::cli_module::run` /
  `crate::cli_scaffold::run` / `crate::cli_shell::run`.
- Add the `odoo-modules` dependency to odoo-service (or a hook crate) and
  replace the `modules.db.*` todos of cli_db.rs (the exact Python signatures
  are in the todo messages); the URL branch of `load` needs a temp file for
  the fetched dump (`odoo-modules::db::restore` takes a path).
- Replace the `report_configuration` todos of cli_db.rs and cli_shell.rs with
  `crate::cli_server::report_configuration()` and the `start_server` todo of
  cli_shell.rs with `crate::server::start(None, true)` (unit service-server).
- cli_module.rs: wire `modules.module::get_module_path` /
  `initialize_sys_path` (modules-graph), `modules.loading::force_demo`
  (modules-loading), `Records::mapped`/`Records::filtered` (orm-records) and
  the `ir.module.module` model methods (`update_list`, `_import_zipfile`,
  `button_*` — base-ir-model); the `Registry::new` call is already the shim's
  signature and becomes functional when orm-registry lands.
- cli_shell.rs: the `res.users` `context_get()` call needs the base addon's
  model; the `Registry::get_or_new` call becomes functional with
  orm-registry. The REPL itself (`Console::interact`, the non-tty
  `exec` branch and the three interface REPLs) needs a design decision on the
  shell's host language — the namespace is ready in `LocalVars`.
- cli_scaffold.rs: extend `odoo_tools::rendering_tools` (or the scaffold) with
  the jinja2 statements `{%- set var = expr -%}` (whitespace-control `{{`-`-}}`
  trimming), `{% for x in range(n) %}...{% endfor %}` loops with arithmetic
  expressions (`{{ item * 10 }}`), and the filters `|snake` / `|pascal`
  (scaffold.py:46-61, ported in this unit) and `|format`
  (`"%s.%s"|format(a, b)` = Python `%`-formatting). Until then
  `odoo-bin scaffold MyModule` with the `default` template renders 5 of its
  10 files and fails loudly on `controllers/controllers.py.template`.
- The scratch crate `porting/tmp/units/cli-db/src/lib.rs` was extended by
  hand with the cli-base modules (`cli_cloc`, `cli_deploy`, `cli_duplicate`,
  `cli_help`, `cli_neutralize`, `cli_server`, `cli_start`): cli_command.rs
  references them, but the cli-db unit entry in
  porting/scripts/make_unit_crates.ps1 only includes `cli_command`. Add those
  modules to the `Includes` of the `cli-db` (and `cli-dev`) unit entries;
  regenerating as-is would break `u.cmd cli-db check`.
