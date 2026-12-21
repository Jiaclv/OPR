# cli-dev
- Crate: odoo-service
- Source: odoo/cli/i18n.py, odoo/cli/obfuscate.py, odoo/cli/upgrade_code.py
- Status: complete for this unit's files (every symbol of the 3 Python files
  has a Rust home; the bodies that need other units' modules — or a Python
  interpreter — are `todo!()`, listed below). 41 new `#[test]`s pass, zero
  warnings (`u.cmd cli-dev test`: 78 passed incl. cli-base's 37).

## Ported
- cli_i18n.rs: `EXPORT_EXTENSIONS`/`IMPORT_EXTENSIONS`, the three subparsers
  (`import`/`export`/`loadlang`, each with `-c`/`-d` plus its own options)
  built on cli_command's minimal argparse (`expand_nargs_plus` +
  `positional_values` give the `nargs='+'` of `files`/`languages`/`modules`),
  `parse_i18n_args` (argparse-shaped errors, exit 2), `-h/--help` rendering
  with the shared epilog, `config_args` (`['--no-http']` + `-c`/`-d`),
  `run` (parse_config, the single-database check, subcommand dispatch),
  `get_languages` (the `res.lang` search through `Records::call` with the
  `Domain::or_all([iso_code in .., code in ..])` domain, `active_test=False`
  context, not-found/not-installed warnings), `mapped_str`/`filtered_records`
  (the recordset helpers, per-record `get`), `import` (path validation with
  `OrderedSet` + extension/existence filter), `export` (`--output`
  validation, the `pot` removal, `ir.module.module` `search_fetch` +
  not-found/not-installed filtering, the one-file vs per-module-i18n-folder
  branches), `export_file` (stdout vs file, `pot`→`po` format), `loadlang`;
  12 tests.
- cli_obfuscate.rs: `DEFAULT_FIELDS` (the 28 hardcoded pairs), the option
  group specs (`--pwd/--fields/--exclude/--file/--unobfuscate/--allfields/
  --vacuum/--pertablecommit/-y`), `FieldKind`/`field_kind` (text/varchar →
  string, jsonb → json), `parse_field_spec` (the `tuple(f.split('.'))`
  unpacking errors), `collect_fields` (defaults + `--fields` + `--file`
  lines − `--exclude`; `--allfields` ignores with an error log), `group_tables`
  (the `t[0:3] != 'ir_' and '.' not in t` rule), `input`/`confirmed`
  (`confirm_not_secure`'s two prompts), `Obfuscate` (`_ensure_cr`, `begin`
  ("begin work" + pgcrypto), `commit`/`rollback`, `set_pwd`/`check_pwd`/
  `clear_pwd`, `cypher_string`/`uncypher_string` (named placeholders spelled
  out positionally), `check_field`, `get_all_fields`, `json_keys`,
  `convert_table` (string and jsonb branches, `jsonb_set` nesting,
  `with_commit` cycle), `confirm_not_secure`, `work` (the whole
  `with registry.cursor()` body)), `json_cypherings`, `update_sql`,
  `run` (empty args → help + 0; `ERROR: %s` + 1 wrapper), pre-parse +
  `parse_config` forwarding, the `--pwd`/`--allfields`/`-d` validations;
  15 tests.
- cli_upgrade_code.rs: `AVAILABLE_EXT`, `FileAccessor` (lazy `content` with
  the FileNotFoundError→None catch, the setter's dirty tracking, `_save`
  (write/delete), the `reset` part), the pathlib-glob subset (`glob_paths`,
  `wildcard_match` with `* ? [seq] [!seq]`, `glob_match` with `**`),
  `FileManager` (modules with a `__manifest__.py`, `_files` with the
  AVAILABLE_EXT/`__pycache__`/`.git`/`is_file` filters, `iter`/`len`,
  `get_modules`, `get_file` (+ the added-files bookkeeping and the
  `ValueError` message), `reset`, `add_to_summary`, `print_progress` (the
  `\033[K{:>4.0%}` line, isatty no-op), `print_summary`), `format_progress`,
  `UpgradeScript`, `upgrade_dir` (ROOT = `config.root_path()`),
  `get_upgrade_code_scripts` (sorted, `partition('-')[0]` versions,
  `from <= v <= to`), `resolve_script` (absolute path, unique
  `*<name>*.py` candidate, the `relative_to(UPGRADE)` safeguard),
  `migrate`/`migrate_in` (script selection, the save loop sorted by path
  with `updated:`/`deleted:` prints, `dry_run`, `is_dirty`), the
  `--script/--from` mutually exclusive required group, `--to` (default
  `parse_version(release.version)`), `--glob`, `--dry-run`,
  `--addons-path` (comma split), `run` (exit `int(is_dirty)`); 14 tests.

## Not ported (todo!() in code)
- cli_i18n.rs `translation_importer_load_save` — the `TranslationImporter`
  construction + `load` loop + `save` of `_import`
  (i18n.py:167-174; unit modules-translate-io).
- cli_i18n.rs `trans_export` — `tools.translate.trans_export`
  (translate.py:1618, called from i18n.py:236/245; unit modules-translate-io).
- cli_i18n.rs `load_language` — `tools.translate.load_language`
  (translate.py:2415, called from i18n.py:252; unit modules-translate-io).
- cli_i18n.rs `get_module_path` — `odoo.modules.get_module_path`
  (i18n.py:222; unit modules-graph).
- cli_upgrade_code.rs `run_script` — `module.upgrade(file_manager)`
  (upgrade_code.py:236) runs a Python script (no interpreter in the port);
  the scripts stay Python. Everything around it (discovery, file traversal,
  report, exit code) is real and tested.
- cli_upgrade_code.rs `initialize_sys_path` —
  `odoo.modules.initialize_sys_path` + `options.addons_path =
  odoo.addons.__path__` (upgrade_code.py:299-300; unit modules-graph). Until
  it is ported `upgrade_code` cannot run past this point (exit 1 with the
  todo), by design.
- No `todo!()` in cli_obfuscate.rs; at run time it needs
  `Registry::get_or_new` (unit orm-registry) and PostgreSQL with pgcrypto.

## Dropped (no Rust equivalent needed)
- `SubcommandHelpFormatter`/`RawTextHelpFormatter`/`max_help_position=80`
  and the `textwrap.dedent` mechanics — the help is rendered by
  `cli_command::format_help` (no re-wrapping); the epilog is a plain string.
- upgrade_code's standalone-execution branch (the `except ImportError`
  fallback with its simplified `Command` and the `sys.path` juggling,
  upgrade_code.py:45-70) — the port always runs as an odoo command; only the
  standalone `--addons-path` lambda (comma split) is used for that option's
  type.
- `importlib.util.spec_from_file_location`/`ModuleType` — the scripts stay
  Python; `get_upgrade_code_scripts` returns `(name, path)` pairs.
- The class-body `if sys.stdout.isatty():` conditional methods of FileManager
  — a runtime `is_terminal()` check in `print_progress`.

## Deviations from the Python behaviour
- i18n: the minimal parser takes one value per positional/option, so
  `nargs='+'` is rebuilt: values following `-l/--languages` are re-emitted as
  repeated flags (`-l fr en` parses like `-l fr -l en`, append), extra
  non-option arguments join `files`/`modules`. A repeated `-l` therefore
  accumulates where argparse's `nargs='+'` would keep the last occurrence.
- i18n: `-h/--help` is answered before parsing (top-level or subcommand
  help + exit 0), the rest of the argparse error messages are close
  renderings (usage line not re-printed, requireds joined in one message).
- i18n: the "not found" warnings list codes/modules in the order they were
  given; Python collects them in a `set` (arbitrary order).
- i18n: `res.lang`/`ir.module.module` are reached through `Records::call`
  (`search`, `search_fetch`) — this needs the base addon model classes
  registered in the registry (integration); `mapped`/`filtered` are emulated
  with per-record `get`.
- i18n: `loadlang` without `-l` ends quietly with 0 (Python passes
  `languages=None` into the search, which finds nothing); the
  TranslationImporter todo sits after the language check (its construction
  has no side effects in Python either).
- i18n: `--output` extension checks happen before the database is opened
  (Python does them in the same order).
- obfuscate: the obfuscate options are pre-parsed per command (like
  duplicate/neutralize) and the remaining args go to `parse_config`; with no
  arguments only this command's options are shown, not the whole config
  parser help.
- obfuscate: malformed field specs (`"table"`, `"a.b.c"`) fail before
  connecting, with the same messages Python raises later while unpacking
  ("tuple index out of range" / "too many values to unpack (expected 2)");
  `--exclude` entries are parsed leniently (a malformed entry never matches).
- obfuscate: the per-table column sets are `BTreeSet`s (sorted) where Python
  has unordered `set`s — the order of the SET assignments of an UPDATE
  differs (deterministic here).
- obfuscate: EOF on a confirmation prompt gives an empty answer (exit 0
  after rollback); Python's `input()` raises `EOFError`, caught by the
  command's `except` → "ERROR: ..." exit 1.
- obfuscate: `cypher_string`/`uncypher_string` spell the `%(field_name)s`/
  `%(pwd)s` placeholders positionally (`SQL::format_named` only takes plain
  values); the rendered SQL and parameter order are unchanged.
- obfuscate: like the Python source, `begin work` runs inside the cursor's
  already-open transaction (PostgreSQL warns on the nested BEGIN).
- upgrade_code: `ROOT` is `config.root_path()` (the running binary's
  directory in the port) instead of `Path(__file__).parent.parent`, so
  `UPGRADE = <root_path>/upgrade_code`.
- upgrade_code: the `--to` help text freezes the default version literal
  ("20.0+e-20261219") where Python interpolates `release.version`.
- upgrade_code: `-h` is not intercepted — it is an unrecognized argument,
  exit 2 (Python prints the help, exit 0); same gap as the other commands of
  the minimal parser.
- upgrade_code: `FileManager._modules` and the glob walker are sorted /
  walk in `read_dir` order (pathlib's `iterdir`/`glob` have no defined
  order); the walker matches whole relative paths instead of walking
  directory-wise (same resulting set). A pattern that is exactly `**`
  matches files too (pathlib restricts a bare `**` to directories); the
  command only uses `**/*`, `*.py` and `*<name>*.py`.
- Path-string keys (`_files`) use the OS separator, as `str(path)` does on
  Windows in Python.

## Dependencies added
- none (odoo, odoo-tools, odoo-orm, indexmap, futures — all already in
  crates/core/odoo-service/Cargo.toml).

## For the integrator
- Replace the three `run_todo("i18n"/"obfuscate"/"upgrade_code", "cli-dev",
  ..)` entries of `COMMANDS` in cli_command.rs with `crate::cli_i18n::run` /
  `crate::cli_obfuscate::run` / `crate::cli_upgrade_code::run`.
- cli_i18n: wire `translation_importer_load_save`, `trans_export` and
  `load_language` to odoo-modules' translate_io (unit modules-translate-io),
  and `get_module_path` to odoo-modules (unit modules-graph); the dynamic
  `res.lang` / `ir.module.module` calls work once the base addon models are
  registered in the registry.
- cli_obfuscate: runs as soon as `Registry::new` is ported (unit
  orm-registry) and a PostgreSQL server with the pgcrypto extension is
  available; no further wiring needed on the Rust side.
- cli_upgrade_code: `run_script` stays a Python interpreter question (the
  scripts rewrite Python/JS sources; they cannot be translated one by one) —
  decide whether to shell out to python3 or keep the loud todo.
  `initialize_sys_path` needs odoo.modules (unit modules-graph); the
  migrate/save/report logic around it is complete and tested.
- The scratch crate of this unit (porting/tmp/units/cli-dev) had to include
  the cli-base modules by hand (cli_cloc, cli_deploy, cli_duplicate,
  cli_help, cli_neutralize, cli_server, cli_start) because cli_command.rs
  references their `run()`; the generated `Includes` list of
  porting/scripts/make_unit_crates.ps1 for cli-dev only has `cli_command`,
  so a regeneration drops them again — adding the seven modules to that
  list (one line, the script is not this unit's file) makes it permanent.
