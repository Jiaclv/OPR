# modules-loading
- Crate: odoo-modules (unit crate: unit-modules-loading)
- Source: modules/loading.py, modules/migration.py
- Status: partial (every symbol has a Rust home; the gaps are `todo!()` at
  their exact Python line, pending units that do not exist yet —
  modules-convert, modules-translate-io, orm-registry, tests-core, the
  odoo_addons registry — plus graph-node mutation from unit modules-graph)

## Ported
- loading.rs (port of `modules/loading.py`):
  - constants `_FORCED_MODULES` (`['base']`), `MAX_REMOVED_MODULES` (50),
    logger target `odoo.modules.loading`,
  - `LoadMode` (`ConvertMode` of tools.convert, aliased locally until
    modules-convert lands), `LoadKind` (`Literal['data','demo']`, with
    `file_list()` = `package.manifest[kind]`), `IdRef` (alias mirroring
    `crate::convert::IdRef`),
  - `LoadingState`: the loading bookkeeping Python keeps on `Registry`
    (`_reinit_modules`, `_force_upgrade_scripts`,
    `_database_translated_fields`, `_database_company_dependent_fields`)
    while the `Registry` of unit orm-registry does not carry those fields
    (see Deviations),
  - `load_data` (duplicate-file warning, per-file info log,
    `env.cr().flush()` after each file, noupdate = demo, returns whether a
    file was loaded),
  - `load_demo` (savepoint with `flush=false`, derived env
    `su=True, context={'install_demo': True}`, `except Exception` → warning +
    `base.demo_failure_todo` opened + `ir.demo_failure` create, returns
    False on failure),
  - `force_demo` (`assert registry.ready`, `ir.config_parameter.set_int`,
    `UPDATE ir_module_module SET demo=True`, graph of the
    installed/to upgrade/to remove modules, `load_demo` per node,
    `invalidate_model(['demo'])`, `search_count` + commit + `Registry.new`
    rebuild todo + rollback),
  - `load_module_graph` (the full sequence: MigrationManager, per-module
    timing/query bookkeeping, `update_operation` = install/upgrade/reinit,
    module log level, pre-migration with incremental `_setup_models__`,
    `load_openerp_module`, pre_init_hook todo, `registry.load` +
    `descendants(_inherit, _inherits)`, `_models_to_check` bookkeeping of
    the three Python branches, `ir.module.module._check`, `get_values_from_terp`
    + `write`, load data / demo, `UPDATE ir_module_module SET demo`,
    post-migration, `_reflect_field_groups`, `_update_translations(overwrite)`,
    `_init_modules.add`, post_init_hook / `_validate_module_views`,
    `updated_modules.push`, `adapt_version` + state write + flush + commit,
    the tests block (todo, unit tests-core), the per-module log line with
    extras, the final runbot summary line),
  - `_check_module_names` (with the pure helpers `requested_module_names`
    — the `set(...)` minus `'all'` — and `incorrect_module_names` — the
    second query's difference, factored out so they are testable without a
    database),
  - `load_modules` (the whole STEPS 1-10: `initialize_sys_path`, `lock_timeout`,
    `modules_db::is_initialized` / `initialize` / reinit of base, base
    upgrade SQL, base-only graph + ImportError, `pre_upgrade_scripts` via
    `exec_script`, `_database_translated_fields` /
    `_database_company_dependent_fields` reads, `Environment(cr, SUPERUSER_ID)`
    (see `loading_environment`), `load_module_graph`, the
    `load_language` config pop + `setup_models` + `load_language` todo,
    STEP 2 `update_list` / `_check_module_names` / search + `button_install`
    / `button_upgrade` / `downstream_dependencies` reinit,
    `invalidate_model(['state'])`, STEP 3 forced-modules state fix + the
    `while` loop extending the graph until no more modules update,
    the translated-fields untranslate block, `registry.loaded`,
    `_get_modules_to_load_domain` + `search_fetch` missing-modules error,
    STEP 3.5 end-migrations, the inconsistent-states error, STEP 3.6
    `finalize_constraints`, STEP 4 `will_change_registry` +
    `_check_removed_columns` + `ir.model.data._process_end` +
    `base.autovacuum_job._trigger(at=now+1min)` + `res.groups
    ._apply_group_regular` + commit, STEP 5 uninstall (name->id map,
    graph/imported partition, `MAX_REMOVED_MODULES` in reverse graph order,
    `uninstalling_modules`, uninstall_hook todo, `module_uninstall`,
    `loaded=false` + return), STEP 5.5 manual-field models + `init_models`
    todo, STEP 6 `_validate_custom_views` with per-model error warning,
    the assertion-report log, STEP 9 `_register_hook` over `env.values()`
    + flush, STEP 10 `check_null_constraints`),
  - `reset_modules_state` (table existence check, the two UPDATEs, warning),
  - `ModuleLoaderImpl` implementing `odoo_orm::addon::ModuleLoader`
    (ORM_DESIGN.md §10): `load_modules(registry, cr, options)` maps
    `LoadModulesOptions` onto the Python keyword arguments
    (`new_db_demo.unwrap_or(false)` = the Python default) and calls
    `load_modules` through `block_on_loading` (current runtime handle +
    `block_in_place`, or a temporary current-thread runtime at early
    startup),
  - helpers: `loading_environment` (see Deviations), `query_count`
    (`cr.sql_log_count` stand-in), `first_column_strings`, `ret_value` /
    `ret_records` / `ret_object` (Ret destructors, local mirrors of the
    convert.rs helpers), `manifest_value` (the `package.manifest` dict
    rebuilt from `AddonManifest`, for `get_values_from_terp`),
    `finalize_constraints` (the STEP 3.6 todo helper),
  - 7 `#[test]`s, no database: `_check_module_names` rules (`'all'`
    discarded, unknown names reported, known names ignored), `LoadMode` /
    `LoadKind` strings, `LoadKind::file_list` + `manifest_value` against a
    temporary module on the addons path (via the modules-graph test
    helpers `AddonsPathGuard` / `FS_TESTS_LOCK`), loading constants, the
    `block_on_loading` bridge without a runtime, the `Ret` helper shapes.
- migration.rs (port of `modules/migration.py`):
  - `VERSION_RE` (the VERBOSE regex spelled flat, `[0-9]` classes to keep
    the Python `re.ASCII` semantics),
  - `Stage` (`Literal['pre','post','end']` — the enum makes the
    `assert stage in (...)` unrepresentable),
  - `ModuleScripts` (`self.migrations[pkg.name]`: the `module` /
    `module_upgrades` / `upgrade` maps, iterated in the Python dict order),
  - `MigrationManager` (`new` = `__init__` + `_get_files`, `_get_files`:
    the to-upgrade/force guard, `check_path` of `<module>/migrations` and
    `<module>/upgrades`, `_get_upgrade_path` over `odoo_upgrade_path`,
    `migrate_module`: guard, `installed_version`/`current_version`, the
    version loop with `compare`, `exec_script` per file, `maxversion` and
    the `RUNBOT`-if->20s summary log),
  - `check_path` (`tools.file_path` or `''` on FileNotFoundError — matched
    on the "File not found" message the Rust helper raises),
  - `verify_upgrade_version` (isdir, `tests` skipped, `VERSION_RE` warning),
  - `get_scripts` (`os.listdir` + per-version glob of `*.py`),
  - `convert_version` (0.0.0 kept, >2 dots kept, serie prefix otherwise),
  - `migration_versions` (`_get_migration_versions`: dict-of-first-
    occurrences over the three maps skipping empty lists, stable sort by
    `parse_version(convert_version(k))`, 0.0.0 first in pre / last
    otherwise),
  - `migration_files` (`_get_migration_files`: `{stage}-` basename prefix,
    sorted by basename),
  - `version_in_range` / `version_tail` (the `compare(version)` closure
    incl. the major-less `[2:]` slice comparison),
  - `VALID_MIGRATE_PARAMS` (the `itertools.product` const),
  - `exec_script` (the `version or installed_version` default, the
    `[>v]` / `[v>]` / `[$v]` markers, the `.py` extension check; the script
    load/run is a todo — see Dropped),
  - 9 `#[test]`s, no database: VERSION_RE valid/invalid sets (saas~ shapes
    included), `convert_version`, version ordering + 0.0.0 reordering per
    stage, stage-prefix filtering + basename sorting, the `compare`
    semantics (0.0.0 on change only, major-less scripts not re-run across
    series, boundaries), the `[2:]` tail slice, `VALID_MIGRATE_PARAMS`
    product, `exec_script` skipping non-Python files, `get_scripts`
    against a temporary migrations tree (versions kept, `tests` and
    invalid versions skipped, only `*.py` collected, empty path),
    `check_path` through the addons paths.

## Not ported (todo!() in code)
loading.rs:
- `load_data` — `odoo.tools.convert.convert_file` (unit modules-convert)
  (loading.py:57); the rest of the function (dedup warning, flush, return
  value) is in place around it.
- `force_demo` — `Registry.new(env.cr.dbname, update_module=True)`
  (unit orm-registry) (loading.py:111); commit before it and the
  `env.cr.rollback()` after it are in place.
- `load_module_graph` — `registry.init_models` (unit orm-registry)
  (loading.py:189).
- `load_module_graph` — `pre_init_hook` / `post_init_hook` (loading.py:180,
  241): the hook functions live in `AddonDef.hooks`, reachable only through
  the odoo_addons registry (crate odoo-addons, not ported).
- `load_module_graph` — the tests block `odoo.tests.loader`
  (unit tests-core) (loading.py:262); `test_time` / `test_queries` stay 0
  and the `test_results` failures log (loading.py:292-297) belongs to the
  same todo. `report` (Python `OdooTestResult | None`) is threaded as
  `&mut Option<&mut dyn Any>`.
- `load_module_graph` — `OdooTestResult.wasSuccessful` for the final
  "At least one test failed" message (unit tests-core) (loading.py:586).
- `load_modules` — `tools.translate.load_language` (unit
  modules-translate-io) (loading.py:397).
- `load_modules` — `ModuleGraph._imported_modules` in the reinit branch
  (unit modules-graph: the method is private on the graph; make it public)
  (loading.py:420).
- `load_modules` — `registry.init_models` (loading.py:470 translated-field
  untranslation, loading.py:572 schema re-check) (unit orm-registry).
- `load_modules` — `registry.finalize_constraints` (unit orm-registry)
  (loading.py:495; helper `finalize_constraints` so the later steps stay
  reachable).
- `load_modules` — `uninstall_hook` (loading.py:548, odoo_addons registry).
- `load_modules` — `registry.check_null_constraints` (unit orm-registry)
  (loading.py:598, last statement).
- graph-node mutations, waiting for a public node-mutation accessor on
  `ModuleGraph` (unit modules-graph owns the file): `package.demo = ...`
  (loading.py:214, 221), `package.state = 'installed'` (loading.py:252 —
  the todo sits after the flush and the commit so everything Python does
  before it still happens), `module.state = 'to install'` of the forced
  modules (loading.py:435).
migration.rs:
- `exec_script` — `load_script(pyfile, "odoo.upgrade.<addon>.<version>.<name>")`
  (migration.py:249): migration scripts are Python files and the Rust port
  has no interpreter; the `migrate(cr, installed_version)` call and its
  logging die with it. The `.py` extension check and the `version or
  installed_version` default are ported.

## Dropped (no Rust equivalent needed)
- `exec_script`'s module validation (migration.py:253-265): the
  `hasattr(mod, 'migrate')` AttributeError, the `inspect.signature` check
  against `VALID_MIGRATE_PARAMS` and the TypeError wrapping — they run on
  the imported Python module; `VALID_MIGRATE_PARAMS` is kept as a const for
  reference (tested to be the parameter product).
- `assert isinstance(env.cr, odoo.sql_db.Cursor)` (loading.py:131) — every
  Rust `Environment` carries a real `Cursor`.
- `_logger.getChild(mark)` (migration.py:223) — the logger hierarchy is
  flattened into the message (`mark from .. to ..`).
- The `RUNBOT` log level: the port maps it to INFO (odoo::netsvc
  `python_level_number`), so `_logger.runbot(...)` → `log::info!` and the
  `RUNBOT if elapsed > 20 else INFO` branch collapses to one info log;
  `_logger.critical` → `log::error!` (the log crate has neither level).

## Deviations from the Python behaviour
- The loading bookkeeping Python keeps on `Registry` (`_reinit_modules`,
  `_force_upgrade_scripts`, `_database_translated_fields`,
  `_database_company_dependent_fields`, `_assertion_report`) is threaded
  through the loading as `LoadingState` (+ the `report` argument), because
  the `Registry` of unit orm-registry does not have those fields yet.
  `MigrationManager::new(cr, graph, force_upgrade_scripts)` takes the
  `_force_upgrade_scripts` set explicitly where Python looks it up on
  `Registry(self.cr.dbname)` — during a load that is the same registry.
- `loading_environment`: Python builds the loading environment over the very
  registry it loads (`assert registry is env.registry`). The Rust
  `Environment` holds a shared `Arc<Registry>` while the loading mutates the
  registry through `&mut`, so the environments are built over a snapshot of
  the model classes taken when the loading starts and the mutations go to
  the caller's `&mut Registry`. Model classes registered later in the
  loading are invisible to the environment (every consumer of them hits the
  orm-registry todos anyway); the transaction installed on `cr` stays
  behind with the snapshot.
- `cr.sql_log_count` does not exist on the Rust cursor: the query counts of
  the per-module and final log lines use the global
  `odoo.sql_db.sql_counter` (they cover every cursor, like the Python
  "extra" counts).
- `tools.config._cli_options.pop('load_language')` → the port reads
  `config.language` and clears it through `update_config` (consumed once,
  like the Python pop).
- `incorrect_module_names` is sorted (a Python set's iteration order is
  arbitrary); the warning text is otherwise identical.
- `load_demo` catches `OdooError`s (Python catches every exception); a
  `todo!()` panic — e.g. from the convert_file call inside — propagates
  instead of being recorded as an `ir.demo_failure`. The traceback text
  becomes the error message stored on the failure record.
- `load_modules` STEP 3.6 `finalize_constraints` is a helper returning
  `OdooResult` so the todo does not make the remaining steps unreachable.
- `MigrationManager` does not keep `self.graph`: the graph is read once by
  `_get_files` in `new` (nothing else uses it).
- Python keyword-only defaults of `load_modules` are explicit arguments;
  `ModuleLoaderImpl` maps them from `LoadModulesOptions`
  (`new_db_demo: Option<bool>`, `None` → the Python default `False`).
- `manifest_value` rebuilds the manifest dict the Python source passes to
  `get_values_from_terp` from the parsed manifest (modeled keys + `extra`);
  key ordering may differ from the Python `Manifest` mapping.

## Dependencies added
- none: odoo, odoo-tools, odoo-orm, futures, tokio, indexmap, once_cell,
  regex, chrono, tempfile (tests) were already in
  crates/core/odoo-modules/Cargo.toml.

## For the integrator
- Point the local mirrors at the real modules-convert items once that unit
  lands: `LoadMode` → `crate::convert::ConvertMode`, `IdRef` →
  `crate::convert::IdRef`, `ret_value`/`ret_records` →
  `crate::convert::ret_value`/`ret_records`, and replace the
  `load_data_file` todo with `convert_file(env, &package.name, filename,
  idref, mode, kind == LoadKind::Demo).await?` (loading.py:57).
- Move the `LoadingState` fields onto `Registry` (unit orm-registry owns
  the file) — `_reinit_modules`, `_force_upgrade_scripts`,
  `_database_translated_fields`, `_database_company_dependent_fields` —
  then read them from `registry` in `load_module_graph` / `load_modules`
  and drop the `state` parameter; `MigrationManager::new` goes back to
  `(cr, graph)` reading `registry._force_upgrade_scripts`.
- Make the loading environments share the mutable registry (Python
  `assert registry is env.registry`): the loading-time registry fields
  (`init_modules`, `updated_modules`, `models_to_check`, `loaded`, ...)
  need interior mutability (like `registry_caches` already is) before
  `loading_environment` can hand the real registry to `Environment::new`;
  the transaction installed on `cr` currently keeps the snapshot.
- ModuleGraph (unit modules-graph): add a public node-mutation accessor
  (e.g. `node_mut(&mut self, name) -> Option<&mut ModuleNode>`) and make
  `_imported_modules` public; then replace the four graph-mutation todos
  (loading.py:214, 221, 252, 435) and the reinit `_imported_modules` todo
  (loading.py:420).
- Module hooks: resolve `pre_init_hook` / `post_init_hook` /
  `uninstall_hook` through the odoo_addons registry (`AddonDef.hooks`,
  crate odoo-addons) at loading.py:180 / 241 / 548;
  `load_openerp_module` (module.rs, unit modules-graph) has the same need.
- Tests (unit tests-core): replace the `report: &mut Option<&mut dyn Any>`
  parameter with the real `OdooTestResult` type, port the
  `odoo.tests.loader` block of `load_module_graph` (loading.py:261-277:
  `make_suite([module_name], 'at_install')`, `run_suite`,
  `check_null_constraints` before it, the timing/query counts, the
  `module = ...browse(module_id)` reset) and the failures log
  (loading.py:292), and the final `wasSuccessful` check (loading.py:583).
- orm-registry fills: `registry.init_models` (loading.py:189, 470, 572),
  `registry.finalize_constraints` (loading.py:495 — see the helper),
  `registry.check_null_constraints` (loading.py:598), and the todo bodies
  of `setup_models` / `load` / `descendants` already called here.
- modules-translate-io fills `tools.translate.load_language`
  (loading.py:397).
- `Registry::new` (orm-registry) calls the loader hook
  (`ModuleLoaderImpl`) synchronously: `block_on_loading` uses the current
  tokio handle + `block_in_place` (multi-thread flavour) or builds a
  temporary runtime when called outside any runtime. `block_in_place`
  panics inside a current_thread runtime — call `Registry::new` from a
  blocking context.
- `env.cr().commit()` after STEP 4 and in `force_demo` run through the
  shared cursor, like Python's `module.env.cr.commit()`.
