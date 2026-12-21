# modules-integration
- Crate: odoo-modules (crate-level integration pass; unit crate:
  unit-modules-integration with all 9 modules + the full odoo-orm)
- Source: odoo/modules/*.py, odoo/tools/translate.py (integration of the six
  committed units: modules-db / graph / loading / convert / translate /
  translate-io against the committed odoo-orm)
- Status: complete (every call site whose target has landed is wired; the
  remaining `todo!()`s are the contract gaps / no-equivalent items listed
  below)

## Ported
- translate/lazy.rs: `_get_lang` is `async` now — the `self.env.lang` branch
  awaits `env.lang()` (the two context branches unchanged), the last resort
  (translate.py:1126) builds `api.Environment(cr, uid, {})` over the cursor's
  transaction (`Transaction::current` + `Environment::new`) and reads
  `res.users.context_get().get('lang')` (helper `guess_user_lang`); test
  `test_get_lang_context` drives it with `block_on`.
- translate/stored.rs: `_get_active_by_code` is the real
  `env.model("res.lang").call("_get_active_by", ['code'])` (the keys of the
  returned dict), so `normalize` / `validate` / `written` / `translated` /
  `extract_term_translations` are `async` and alive (the `*_impl` test
  variants unchanged); `adapt_translated_field_value` /
  `adapt_stored_translations` are `async` and do the whole Python body:
  `env.lang or 'en_US'`, the `k == 'en_US' or env['res.lang']._lang_get(k)`
  filter (helper `lang_get_is_truthy`, same Ret match as `Environment::lang`)
  and the `field.convert_to_cache(v, env[field.model_name], True)` /
  `is not None` step of the StoredTranslations branch; `mark_as_copy` reads
  `rec._get_stored_translations(field_name)` (inherent `Records` method) and
  adapts it with the `'%(s) (copy)'` adapter.
- translate/stored.rs `_translated_impl`: the html sanitize hack
  (translate.py:862 `field._validated_cache_value`) is the callable-translate
  branch of `BaseString._validated_cache_value` (fields_textual.py:142):
  `translate.func(|_| None, translation)` — the callable is already in hand.
- translate/lazy.rs `get_translation`: the non-en_US lookup is
  `code_translations().get_python_translations(module, lang).get(source,
  source)` (translate.py:1001; the local crate::translate_io::code instance).
- module.rs: the **addon registry hook** — `set_addon_registry(f: fn() ->
  Vec<AddonDef>)` / `addon_registry()` / `take_addon_registry()` (a `Mutex`
  instead of the loader hook's `OnceLock` so tests can install and restore;
  the server sets it once at start, same cut as
  `odoo_orm::addon::set_module_loader`).
- module.rs `load_openerp_module`: the already-loaded set (Python
  `sys.modules` entries), the addon lookup through `addon_registry()` (a
  missing addon logs critical and raises like the Python ImportError), and
  the post_load hook read from the manifest (see Not ported — `AddonHooks`
  has no `post_load` field).
- module.rs `manifest_get_translations`: the real body —
  `translate_io::get_po_paths` + `get_translations_for_references` with the
  three `ir.module.module` references, `list(ref_translations.values())[-1]`
  and the per-PO-path cache (see Deviations: process-wide instead of
  per-Manifest-instance).
- module.rs: `AddonManifest.display_name` — the manifest's own `name` key
  (Python `info['name']`); `odoo_orm::addon::Manifest` carries the technical
  name in its `name` field and drops the key from `extra`, so the port keeps
  it beside the normalization (`db.initialize` writes it as the `shortdesc`).
- module_graph.rs: `ModuleGraph::node_mut` (the public node mutator the
  loading needs) and `imported_modules` is `pub` (loading.py:420); a
  `#[cfg(test)] insert_node_for_tests` helper the loading tests use too.
- loading.rs: **`LoadingState` is gone** — the bookkeeping lives on the
  registry (`registry.reinit_modules()` / `force_upgrade_scripts()` /
  `database_translated_fields()` / `database_company_dependent_fields()`, the
  Mutex-guarded fields orm-registry appended); STEP 1 writes them, the
  translated-fields step `std::mem::take`s the map like the Python re-assign.
- loading.rs: the local mirrors are gone — `LoadMode` re-exports
  `crate::convert::ConvertMode`, `IdRef` re-exports `crate::convert::IdRef`,
  `ret_value`/`ret_records` come from `crate::convert`, and `load_data_file`
  is `crate::convert::convert_file(env, &package.name, filename, idref, mode,
  noupdate=kind == Demo)` (loading.py:57).
- loading.rs `load_module_graph`: `registry.load_module(&module,
  (addon.models)())` (registry_setup; the AddonDef comes from the addon
  registry, loading.py:182 = registry.load), `registry._setup_models(cr,
  Some(&[]))` (registry_setup, all 5 call sites),
  `odoo_orm::model_classes::descendants_of` (both call sites),
  `registry.init_models(cr, names, context, install)` (loading.py:189, 470,
  572), the pre_init / post_init / uninstall hooks through `run_addon_hook`
  (AddonHooks + addon_registry; loading.py:180, 241, 548, with the
  AttributeError-shaped error when the manifest names a hook the addon does
  not carry), the four node mutations (`package.demo` ×2, `package.state`
  ×2) through `graph_node_mut` — the loop iterates over owned names and
  re-fetches its node so the mutation is visible to `demo_installable` of the
  later nodes, Python order restored (`state` mutation before flush+commit)
  —, the reinit branch reads `graph.imported_modules()`, and
  `MigrationManager::new` receives `registry.force_upgrade_scripts().clone()`
  at its call sites (during a load that *is* the loading registry; see
  Deviations).
- loading.rs: the **test loader hook** — `TestLoader` trait
  (`run_module_suite(module, report) -> Option<TestRunSummary>` = make_suite +
  run_suite + report.update, `Ok(None)` for a suite without tests;
  `report_was_successful() -> Option<bool>` = the
  `registry._assertion_report.wasSuccessful` of the final check) with
  `set_test_loader` / `test_loader` / `take_test_loader`; without a hook the
  loading takes the Python "suite without tests" path (times stay 0, no
  failures log, "Modules loaded."), with one it times the run, re-browses the
  module record, asserts the report exists when the suite ran, and logs the
  failures line and the final "At least one test failed" branch.
- loading.rs `load_modules`: `tools.translate.load_language` is
  `crate::translate_io::load_language` (loading.py:397); STEP 3.6 is
  `registry.finalize_constraints(cr)`; STEP 10 is
  `registry.check_null_constraints(cr)`.
- db.rs `initialize`: the manifest loop (db.py:78-115) —
  `module::all_addon_manifests()`, `create_categories` with the memo, the
  14-column `ir_module_module` INSERT (author/website in `extra`,
  `shortdesc`/`description`/`summary` as `Json({'en_US': ...})` with the
  derived description/icon, `auto_install is not False` — see Deviations,
  `web`/`sequence`/`summary` defaults, `license`), the `ir_model_data`
  `module_<name>` row and the dependency rows with
  `auto_install_required = d in auto_install_requires`.
- db.rs `duplicate` / `restore`: `neutralize::neutralize_database` over a
  fresh cursor of the new db (db.py:509 / 669), `Registry.new(db_name)` =
  `registry_init::Registry::new_registry(db, [], [], [], None, 15)` (faithful:
  update_module False = empty lists), the `ir.config_parameter.init(force)`
  call (by name, db.py:515 / 676), and in restore the
  `ir.attachment._filestore` + `shutil.move` (by name + `move_dir`,
  db.py:678-680).
- db.rs `drop` / `rename`: `odoo_orm::registry::Registry::delete(db_name)`
  (db.py:541 / 689).
- translate_io.rs `load_language`: `res.lang` search with
  `with_context(active_test=False)` + `.int_ids()` and
  `base.language.install.create({'lang_ids': [(6, 0, ids)]})` +
  `lang_install` (translate.py:2426-2428).
- translate_io.rs: the **constants dedup** — the local copies of
  `PYTHON_TRANSLATION_COMMENT`, `JAVASCRIPT_TRANSLATION_COMMENT`,
  `SKIPPED_ELEMENTS`, `TRANSLATED_ATTRS`, `NON_EXPORTED_TRANSLATED_ATTRS`,
  `OWL_TRANSLATED_ATTRS`, `EXPORTING_TERMS` and the reduced
  `is_translatable_attrib(key, has_t_call)` are deleted; the module
  re-exports the single definitions of `crate::translate` /
  `crate::translate::terms` (`is_translatable_attrib(key, node)` is the full
  Python check incl. the `t-call` read); `translate_io/xml.rs` passes the
  node; `translate_io/export.rs` uses `crate::translate::set_exporting_terms`
  around the term export; the module doc header is updated.
- translate_io.rs `get_datafile_translation_path`: `Manifest.for_addon` +
  the `.xml`/`.csv` entries of `data`/`demo` resolved through `file_path`
  (translate.py:2456-2463).
- translate_io/importer.rs `load`: `self.env['res.lang']._lang_get(lang)`
  truthiness (by name; resolves once the base addon registers res.lang) and
  the IOError branch with `crate::translate::get_iso_codes`
  (translate.py:2182, 2190).
- translate_io/code.rs `get_code_translations`: the IOError branch with
  `get_iso_codes` (translate.py:2636); the `_get_translation_upgrade_queries`
  todos reworded to name the real gap (see Not ported).
- translate_io/export.rs: `Records.exists` (translate.py:1881),
  `records.ensure_xml_id(false)` (translate.py:1949), the inherited-field
  grouping via the field's `related` prefix + `class.inherits()` (the same
  chain Python resolves through `inherited_field.related_field`, 1940-1941),
  `odoo.addons.__path__` for `_path_list` and
  `ir.module.module.search_read([('state','=', 'installed')],
  fields=['name'])` for `_installed_modules` (1982-1985), and
  `_extract_resource_attachment_translations(module, lang)` called by name
  with the 8-tuple rows pushed through `push_translation` (2129;
  `export_translatable_resources` became `async` for it).

## Not ported (todo!() in code)
- db.rs `_initialize_db` (db.py:415) and loading.rs `force_demo`
  (loading.py:111) — Python calls `Registry.new(db, update_module=True)`
  with *empty* install/upgrade/reinit lists; the port's
  `registry_init::Registry::new_registry` derives `update_module` from the
  lists and has no explicit flag. Wiring it would silently load without
  updating. Needs an explicit `update_module` parameter in odoo-orm (see For
  the integrator). The rest of `_initialize_db`'s body (the
  `_update_translations` / main-company / admin-password block) sits in the
  same todo.
- module.rs `load_openerp_module` — the `post_load` invocation
  (module.py:548): `odoo_orm::addon::AddonHooks` carries
  pre_init/post_init/uninstall but no `post_load` field; the hook name is
  read from the manifest and the todo fires only for addons that name one.
- module.rs `check_python_external_dependency` (module.py:617) —
  `packaging.Requirement` + `importlib.metadata` have no Rust equivalent
  (kept; `manifest_check_dependencies` still checks the `bin` dependencies).
- migration.rs `exec_script` (migration.py:249) — migration scripts are
  Python files (`load_script`); no Rust interpreter (kept, as before).
- translate/lazy.rs — the stack-introspection todos kept from the unit:
  `_get_translation_source` / `LazyGettext::new` / `LazyTranslate::new`
  (`get_translated_module(<frame>)`; the port takes module/lang explicitly).
- translate_io.rs `get_locales`'s `locale.getlocale` and `resetlocale`'s
  `locale.setlocale` — the C locale API has no Rust equivalent (kept).
- translate_io/export.rs `model_is_translatable` (translate.py:1877) —
  `ModelMeta` has no `_translate` flag (contract gap in odoo-orm).
- translate_io/export.rs `FieldDef.export_string_translation`
  (translate.py:1842) — the attribute is in the ORM's valid-field-parameter
  list but is not stored on `FieldDef` (contract gap).
- translate_io/export.rs `_get_translation_dictionary` (translate.py:1851),
  translate_io/importer.rs `StoredTranslations.translated`
  (translate.py:2276), translate_io/code.rs `ParsedTranslation` +
  `field.translate(terms_mapping.get, src_value)` (translate.py:2754, 2760,
  2764) — the ported counterparts exist and are callable, but they need the
  *field's* `TranslateFunc`, and the ORM stores only an opaque
  `TranslateSpec::Callable(ClosureFn)` with no way to recover the
  xml/html TranslateFunc (contract gap; see For the integrator).
- translate_io/export.rs `_babel_extract_terms` — the Babel
  `extract_python` / `extract_javascript` extractors have no Rust equivalent
  (kept, as before; the qweb/spreadsheet branches are wired).

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status files; nothing new dropped in this pass —
  `load_openerp_module`'s `TYPED_FIELD_DEFINITION_RE` circular-import
  diagnosis stays dropped: there is no Python traceback to diagnose)
- The `is_translatable_attrib(key, has_t_call)` reduced signature of
  translate_io.rs is deleted in favour of the full one (see Ported) — not a
  drop of behaviour, the opposite.

## Deviations from the Python behaviour
- `manifest_get_translations` caches per process
  (`MANIFEST_TRANSLATIONS`), Python per `Manifest` instance
  (`__manifest_translations`): the port's `AddonManifest` values are rebuilt
  on every lookup, so an instance cache would never hit. Same keys/values,
  longer lifetime (until the process ends).
- db.rs `initialize`: `info['auto_install'] is not False` — the port keeps
  `auto_install` as bool + `auto_install_requires`, so `True` and a
  non-empty list give True; an explicit empty list `'auto_install': []`
  also gave True in Python and gives False here (the empty list is
  indistinguishable from the default False after normalization). For
  `auto_install: True` with dependencies Python would actually raise
  TypeError (`d in True`); the port writes `auto_install_required=False`.
- db.rs `initialize`: the `shortdesc` comes from `AddonManifest.display_name`
  (the manifest's `name` key); when a manifest has no `name` key at all,
  Python would KeyError and the port writes `''`.
- loading.rs: the loading bookkeeping is read from the loading `&mut
  Registry` (`force_upgrade_scripts` cloned once per `MigrationManager::new`
  call) where Python re-reads `Registry(self.cr.dbname)` per lookup — during
  a load that is the same set, the server only fills it before the load.
- loading.rs: `registry.database_translated_fields()` is
  `IndexMap<String, String>` (orm-registry's shape) — the `translate` column
  values are stored as their string form; the loading only ever reads the
  keys back (as Python does).
- loading.rs: `report` (`registry._assertion_report`) has no home on the
  Rust `Registry`; it stays `None` unless a test loader hook carries it, so
  the final check logs "Modules loaded." exactly when Python logs it with no
  report installed.
- loading.rs: `run_addon_hook` passes `env.try_model(module_name)` — an
  empty recordset over the loading environment's snapshot registry; a hook
  on a model that is not registered yet errors until the loading
  environments share the live registry (pre-existing deviation, see
  modules-loading.md).
- loading.rs: the forced-modules mutation now happens in the Python order
  (state write before flush/commit) instead of the previous placeholder
  order; `package.demo` mutations are visible to the following nodes'
  `demo_installable`, like Python.
- translate_io.rs: the export flag is process-wide
  (`crate::translate::set_exporting_terms`) as before, now shared by both
  halves through one static.

## Dependencies added
- none (everything used was already in crates/core/odoo-modules/Cargo.toml).

## For the integrator
- **odoo-orm** (not touched here):
  - `registry.rs` still carries the four `todo!()` stubs (`new`, `load`,
    `setup_models`, `descendants`) — odoo-modules now calls the real
    implementations directly (`registry_init::Registry::new_registry`,
    `registry_setup::Registry::load_module` / `_setup_models`,
    `model_classes::descendants_of`), so the stubs only matter for other
    callers (`Registry::get_or_new` still routes into the `new` stub and is
    what `translate_io::load_language` / `TranslationImporter::new` use at
    runtime).
  - `registry_init.rs` `init_db_bookkeeping` (registry.py:353) is still a
    `todo!` pointing at `odoo_modules::db::has_unaccent / has_trigram /
    has_bytewise_collation` — those now exist in this crate; odoo-orm can
    wire it.
  - Contract gaps to close (each unblocks a `todo!` listed above):
    `new_registry`/`Registry::new` need an explicit `update_module` flag
    (db.py:415, loading.py:111); `AddonHooks` needs a `post_load` field
    (module.py:548); `FieldDef` should store `export_string_translation`
    (translate.py:1842); the field's `TranslateFunc` must be recoverable
    (e.g. `TranslateSpec::Xml/Html` variants or a registry of callables)
    for translate.py:1851 / 2276 / 2754 / 2760 / 2764; `ModelMeta` needs a
    `_translate` flag (translate.py:1877); `Manifest` should keep the
    manifest's `name` key (currently compensated by
    `AddonManifest.display_name`, set in module.rs — drop it when odoo-orm
    keeps the key in `extra`).
  - `_initialize_db` (db.py:415-460): besides the `Registry.new` gap, the
    env block after it (`ir.module.module.search` + `_update_translations`,
    `res.country` / `res.users` writes, `env.ref('base.main_company')`,
    admin password/lang/login) is still inside the same todo — port it when
    the registry call can be made.
  - loading environments still build over a snapshot registry
    (`loading_environment`); making them share the live registry (Python
    `assert registry is env.registry`) needs the remaining loading-time
    registry fields interior-mutable (orm-registry's list). The addon hooks
    resolve through `module::addon_registry()` — the server must call
    `odoo_modules::module::set_addon_registry(...)` and
    `odoo_modules::loading::set_test_loader(...)` at startup (next to
    `set_module_loader`).
- **odoo-tests** (unit tests-core): wire `set_test_loader` with an
  implementation over `odoo.tests.loader` — `run_module_suite` =
  `make_suite([module_name], 'at_install')` + `run_suite(suite,
  global_report=report)` + `report.update(test_results)`, returning
  `TestRunSummary { failures_count, errors_count, tests_run,
  was_successful }` (None for an empty suite); `report_was_successful` =
  the server's assertion report. The `report: &mut Option<&mut dyn Any>`
  parameter of `load_module_graph` stays the hand-off point until then.
- **integration.md** (the lead's list): the odoo-modules entries are all
  handled by this pass — `Manifest` ↔ module.rs mapping is unchanged (the
  free functions + `AddonManifest`, now complete with
  `manifest_get_translations`); `db.rs`'s `all_addon_manifests` /
  `neutralize_database` todos are wired; `load_openerp_module` resolves
  through the addon registry hook; `manifest_get_translations` uses
  `get_po_paths`; `load_data` uses `convert::convert_file` and the local
  mirrors are gone; `LoadingState` is gone (registry fields); `Registry::new`
  calls the loader hook through `block_on_loading` (unchanged). Update the
  list there when the odoo-orm contract gaps above close.
