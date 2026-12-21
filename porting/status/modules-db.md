# modules-db
- Crate: odoo-modules (unit crate: unit-modules-db)
- Source: modules/db.py
- Status: partial (every symbol has a Rust home; some function bodies are
  `todo!()` pending units modules-graph / orm-registry / modules-loading)

## Ported
- db.rs: `DB_NAME_RE`, `random_serial` (RANDOM_SERIAL), `is_initialized`,
  `initialize` (base_data.sql part + auto-install loop; manifest loop todo),
  `create_categories`, `FunctionStatus`, `has_unaccent`, `has_bytewise_collation`,
  `has_trigram`, `verify_db_management_enabled`, `verify_admin_password`,
  `country_timezones` (+ `zoneinfo_paths`, `parse_zone_tab`), `_check_faketime_mode`,
  `database_exists_error` (DatabaseExists), `_create_empty_database`, `_initialize_db`
  (todo at Registry::new), `create`, `duplicate` (DDL + filestore copy; neutralize/
  registry todo), `_drop_conn`, `drop` (todo at Registry.delete, rest implemented),
  `_dump_db_manifest` (+ `pg_version_string`), `dump` (+ `zip_dump_dir`,
  `zip_walk`, `splitext`, `write_json_indent_4`, `token_hex`), `restore`
  (existence check, zip extraction, psql; neutralize/registry todo), `rename`
  (todo at Registry.delete, rest implemented), `list_dbs`, `exist`,
  `copy_dir` (shutil.copytree), `move_dir` (shutil.move)
- 13 `#[test]`s next to the code (no database needed): name validation,
  FunctionStatus values, zone.tab parsing (incl. the 3-fields ValueError shape),
  country_timezones caching, pg_version strings, indent-4 manifest JSON,
  Python-repr error messages, token_hex, splitext edge cases, zip roundtrip
  (dump.sql first, junk skipped), verify_admin_password /
  verify_db_management_enabled / list_dbs --database shortcut against the
  in-process config.

## Not ported (todo!() in code)
- initialize manifest loop — uses `Manifest.all_addon_manifests` (unit
  modules-graph) (db.py:79); the skip_auto_install check and the auto-install
  while-loop below it are implemented and become reachable once the loop is
  ported (function carries `#[allow(unreachable_code)]`).
- _initialize_db body — uses `Registry::new` / `load_module_graph`
  (unit orm-registry / modules-loading) (db.py:415); `load_language` config
  write is done, the Environment/recordset part is described in a comment.
- duplicate — neutralize_database branch uses `neutralize.neutralize_database`
  (unit modules-graph) (db.py:509) and the dbuuid refresh uses
  `Registry::new` + `ir.config_parameter.init` (unit orm-registry) (db.py:511);
  the filestore copy below is implemented.
- drop — `Registry.delete` (unit orm-registry) (db.py:541); close_db, DROP
  DATABASE, logging and filestore removal are implemented.
- restore — neutralize (db.py:669) and `Registry::new` + `ir.config_parameter.init`
  + `ir.attachment._filestore` (db.py:671) (units modules-graph / orm-registry);
  extraction and the psql run are implemented.
- rename — `Registry.delete` (unit orm-registry) (db.py:689); ALTER DATABASE
  and the filestore move are implemented.
- dump / restore need `find_pg_tool` (odoo-tools misc/paths.rs) which is itself
  a `todo!()` of unit tools-b — the call sites call through and will work as
  soon as tools-b implements it.

## Dropped (no Rust equivalent needed)
- `log_exceptions=False` kwarg of `cr.execute` (db.py:353) — the Rust
  `Cursor::execute` has no per-call logging switch; errors are always logged
  by the connector.
- `assert cr._cnx.autocommit` in `_drop_conn` (db.py:528-529) — the Rust
  cursor has no autocommit flag; the dbname assert is a `debug_assert_eq!`.
- tzdata package lookup in `country_timezones` (db.py:289) — no tzdata
  package in Rust; chrono-tz embeds the zone data without zone.tab, so only
  `PYTHONTZPATH` / the OS zoneinfo directories are searched (empty on
  Windows, like Python's zoneinfo without tzdata).

## Deviations from the Python behaviour
- `DatabaseExists(UserError, ValueError)` → `database_exists_error()` returning
  `OdooError::user(...)` (one error enum per exception family).
- Python keyword-only defaults (`user_login='admin'`, `backup_format='zip'`,
  `with_filestore=True`, `force=False`, `memo=None`) are not expressible on
  Rust functions; callers pass every argument (documented in the doc comments).
- `execute_autocommit`: psycopg2's `cr._cnx.autocommit = True` has no
  equivalent in `odoo::sql_db::Cursor` (base crate), so the DDL statements
  (`CREATE DATABASE`, `DROP DATABASE`, `ALTER DATABASE ... RENAME`) run through
  a private helper that batches `COMMIT; <statement>` — the statement then runs
  in autocommit exactly like the Python, but the cursor's transaction state is
  stale afterwards (all callers close it immediately, like the Python `with`
  blocks) and one no-op BEGIN/COMMIT round trip is added.
- `_dump_db_manifest` asks `SELECT current_setting('server_version_num')::int`
  instead of reading psycopg2's `connection.server_version` attribute (the Rust
  cursor does not expose it); the `"%d.%d" % divmod(...)` computation is
  reproduced by `pg_version_string`.
- The `%s` of the faketime `CREATE OR REPLACE FUNCTION` sits inside a `$$`
  dollar-quoted body, which `odoo::sql_db` does not interpolate (psycopg2's
  plain % formatting does); the integer offset is inlined with `format!`.
- `_dump_db_manifest` / `dump` write JSON with serde_json (indent=4 formatter);
  `version_info` is serialized as the Python tuple `[20, 0, 0, "final", 0]`.
- `osutil.zip_dir` (unit tools-b, itself a `todo!()`) is not part of this
  unit's crate, so `dump` carries a local port `zip_dump_dir`/`zip_walk` with
  the same semantics (include_dir=False, fnct_sort on basenames, junk-file
  filter, zip64, deflate) and two small differences: entry names use `/`
  separators (zip convention; the Python version would write platform
  separators, breaking `restore`'s `filestore/` filter on Windows), and the
  archive is built in memory before being written to the stream (the zip crate
  needs a `Seek` writer; Python streams into unseekable file objects).
- `create_categories` mirrors Python's `if category_id := memo.get(xml_id):`
  truthiness (an id of 0 is looked up again).
- `restore`'s zip extraction sanitizes member paths like `zipfile.extractall`
  (drive letters and empty/`.`/`..` components dropped); symlinked files are
  skipped in `zip_dump_dir` (Python would write symlinked *files* via their
  target, os.walk also does not descend into directory symlinks).
- `verify_admin_password` clones the config, verifies, and writes the config
  back only when the stored hash was updated (Python mutates the global
  in place).
- `country_timezones` keys are an IndexMap (insertion order kept, like a
  Python dict) returning `&'static` (functools.cache).
- `e.add_note(...)` on caught psycopg2 errors appends the note to the message
  (OdooError has no notes field).

## Dependencies added
- none beyond the unit crate's existing list (`zip`, `tempfile`, `rand`,
  `hex`, `serde`, `serde_json`, `indexmap`, `regex`, `once_cell`, `chrono`,
  `tokio` were already in porting/tmp/units/modules-db/Cargo.toml).

## For the integrator
- Replace the five `todo!()` call sites once units modules-graph (Manifest /
  neutralize) and orm-registry / modules-loading (Registry) are in; the
  surrounding code is already in place and in Python order.
- `crates/core/odoo-modules/src/db.rs` imports the tools modules as
  `crate::odoo_tools::{...}` because the unit scratch crate exposes them as an
  internal alias module. In the real odoo-modules crate, either add
  `pub use odoo_tools;` to `crates/core/odoo-modules/src/lib.rs` (then the
  imports resolve unchanged) or rewrite the two `use crate::odoo_tools::...`
  lines to `use odoo_tools::...` (marked with a NOTE at the top of db.rs).
- Base crate gap: `odoo::sql_db::Cursor` has no psycopg2 `autocommit` mode; the
  `execute_autocommit` helper emulates it by batching `COMMIT;` before the
  DDL. A proper autocommit/raw-connection API in sql_db.rs would let this
  helper (and the Python `cr._cnx.autocommit = True` lines) become a one-liner.
- Python callers use keyword arguments; `create`/`_initialize_db` in Rust take
  all arguments positionally — the service layer must pass `user_login`
  explicitly (default 'admin').
