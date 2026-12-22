# base-ir-module
- Crate: odoo_addon_base (`crates/addons/base`)
- Source: addons/base/models/ir_module.py; wizard/base_module_update.py;
  wizard/base_module_upgrade.py; wizard/base_module_uninstall.py;
  report/report_base_report_irmodulereference.py
- Status: complete (every symbol has a Rust home; the odoo.modules / docutils
  / lxml / translation gaps are `todo!()` at their exact Python lines)

## Ported
- ir_module.rs (entry, ports the module-level part of ir_module.py):
  `ACTION_DICT` (`action_dict()`), `backup` (pure, tested),
  `assert_log_admin_access` — the decorator becomes the macro
  `assert_log_admin_access!(name, func, wrapper)` + the shared
  `check_admin_access` (a `MethodFn` is a fn pointer and cannot capture, so
  the Python closure-of-a-decorator becomes one generated wrapper fn per
  decorated method), `STATES` / `DEP_STATES` (`states()` / `dep_states()`),
  `XML_DECLARATION`, `textwrap.dedent` (the Python 3.13 semantics,
  indent over every non-blank line, whitespace-only lines emptied, margin
  stripped from every line; tested against the interpreter's outputs),
  `html_escape` (the `Markup('%s') %` fallback of `_get_desc`), `RetExt`
  (the `Ret -> Value` helper shared by the submodules), `defs()`.
- ir_module/category.rs: `IrModuleCategory` (fields, `_compute_xml_id`,
  `_check_parent_not_circular` — the `_has_cycle` call is dynamic, see For
  the integrator).
- ir_module/module.rs + `ir_module/module/` (the `IrModuleModule` class, one
  submodule per theme — computes / flows / manifest — the Python class is one
  880-line file):
  - module.rs: the struct, the 32 fields (Python order, the `_name_uniq`
    constraint, `_rec_name='shortdesc'`, `_order`, the STATES and license
    selections), the odoo.modules / TranslationImporter stub helpers, the
    pure helpers (`get_values_from_terp_values`,
    `external_dependency_message`, `is_operational_error`,
    `registry_method_fn`, `FORCED_MODULES`) and the guarded-method macro
    invocations,
  - module/computes.rs: `get_module_info` (classmethod -> `.model()`),
    `_get_desc`, `_get_latest_version` (with `adapt_version('1.0')` through
    `odoo_orm::addon::adapt_version`), `_get_views` (ir.model.data grouping +
    browse().exists() + the sorted view/report/menu lines), `_get_icon_image`
    (file_open + `odoo_tools::business_data::get_flag`),
  - module/flows.rs: `_unlink_except_installed`
    (`@api.ondelete(at_uninstall=False)`), `_get_modules_to_load_domain`,
    `check_external_dependencies` (message text factored into the pure
    `external_dependency_message`, tested; the manifest check is a todo),
    `_state_update` (the full recursion with the level<1 guard, tested),
    `button_install` (the auto-install loop with `must_install`, the
    individual-exclusion walk, the exclusive-category check with the
    transitive `closure()` and the selection labels from `fields_get`),
    `button_immediate_install` (the request `allowed_company_ids` update
    through `odoo_http::root::request_opt()`), `button_reset_state`,
    `check_module_update`, `module_uninstall`, `_remove_copied_views`
    (Domain.OR in the legacy prefix form), `downstream_dependencies` (raw
    SQL, the recursive walk boxed; typed helper + registered form),
    `upstream_dependencies` (the recursive CTE through `SQL::format_named` +
    `env.execute_query`; typed helper + registered form), `next`,
    `_button_immediate_function` (registry-ready check, the current_test
    guard, the three locks with the psycopg2.OperationalError mapping
    (`is_operational_error`), `Registry::new_registry` + rollback, the
    `next()` config and the reload action), `button_immediate_uninstall`,
    `button_uninstall` (server_wide_modules ∪ `_FORCED_MODULES`),
    `button_uninstall_wizard`, `button_immediate_upgrade`, `button_upgrade`
    (the base special-case, the dependency walk, the `imported` column
    filter through `odoo_tools::sql::column_exists`, the to-install
    scheduling),
  - module/manifest.rs: `get_values_from_terp` (the method wrapper),
    `create` (the `module_<name>` ir.model.data rows), `update_list`
    (known-mods context, the version compare through
    `odoo_tools::parse_version`, create/write branches — the manifest source
    is a todo), `_update_from_terp`, `_update_dependencies`,
    `_update_countries` (the module_memo_country memo populated per call,
    see Deviations), `_update_exclusions`, `_update_category` (the
    ancestry-loop fix, the `categs != current_category_path` compare),
    `_update_translations` (get_installed, the state filter, the
    dependencies dict), `_check`, `_get`, `_get_id` (ormcache registered),
    `_installed` (ormcache), `search_panel_select_range` (the category
    branch: the child_of domain, the excluded xmlids through `env.ref_`, the
    counters via search_count), `_load_module_terms` (the
    TranslationImporter call sites as stub methods),
    `_load_non_installed_modules_manifest_terms`,
    `_extract_resource_attachment_translations` (the empty generator ->
    empty list).
  `get_module_info` (classmethod -> `.model()`), `_get_desc`,
  `_get_latest_version` (with `adapt_version('1.0')` through
  `odoo_orm::addon::adapt_version`), `_get_views` (ir.model.data grouping +
  browse().exists() + the sorted view/report/menu lines), `_get_icon_image`
  (file_open + `odoo_tools::business_data::get_flag`), `_unlink_except_installed`
  (`@api.ondelete(at_uninstall=False)`), `_get_modules_to_load_domain`,
  `check_external_dependencies` (message text factored into the pure
  `external_dependency_message`, tested; the manifest check is a todo),
  `_state_update` (the full recursion with the level<1 guard, tested),
  `button_install` (the auto-install loop with `must_install`, the
  individual-exclusion walk, the exclusive-category check with the
  transitive `closure()` and the selection labels from `fields_get`),
  `button_immediate_install` (the request `allowed_company_ids` update through
  `odoo_http::root::request_opt()`), `button_reset_state`,
  `check_module_update`, `module_uninstall`, `_remove_copied_views`
  (Domain.OR in the legacy prefix form), `downstream_dependencies` (raw SQL,
  the recursive walk boxed; typed helper + registered form),
  `upstream_dependencies` (the recursive CTE through
  `SQL::format_named` + `env.execute_query`; typed helper + registered form),
  `next`, `_button_immediate_function` (registry-ready check, the
  current_test guard, the three locks with the psycopg2.OperationalError
  mapping (`is_operational_error`), `Registry::new_registry` + rollback, the
  `next()` config and the reload action), `button_immediate_uninstall`,
  `button_uninstall` (server_wide_modules ∪ `_FORCED_MODULES`), 
  `button_uninstall_wizard`, `button_immediate_upgrade`, `button_upgrade`
  (the base special-case, the dependency walk, the `imported` column filter
  through `odoo_tools::sql::column_exists`, the to-install scheduling),
  `get_values_from_terp` (pure fn `get_values_from_terp_values`, tested:
  dedent, the `auto_install is not False` identity rule, the url fallback,
  the contributors join), `create` (the `module_<name>` ir.model.data rows),
  `update_list` (known-mods context, the version compare through
  `odoo_tools::parse_version`, create/write branches — the manifest source is
  a todo), `_update_from_terp`, `_update_dependencies`, `_update_countries`
  (the module_memo_country memo populated per call, see Deviations),
  `_update_exclusions`, `_update_category` (the ancestry-loop fix, the
  `categs != current_category_path` compare), `_update_translations`
  (get_installed, the state filter, the dependencies dict),
  `_check`, `_get`, `_get_id` (ormcache registered), `_installed` (ormcache),
  `search_panel_select_range` (the category branch: the child_of domain, the
  excluded xmlids through `env.ref_`, the counters via search_count),
  `_load_module_terms` (the TranslationImporter call sites as stub
  methods), `_load_non_installed_modules_manifest_terms`,
  `_extract_resource_attachment_translations` (the empty generator -> empty
  list).
- ir_module/dependency.rs: `IrModuleModuleDependency` (fields incl. the
  DEP_STATES selection, `_compute_depend`, `_search_depend` — the
  NotImplemented branch becomes an internal error, `_compute_state`,
  `all_dependencies` with the `search_direct_deps` helper — the
  `web_search_read` call is a todo) and `IrModuleModuleExclusion`
  (`_compute_exclusion`, `_search_exclusion`, `_compute_state`).
- ir_module/base_module_update.rs: `BaseModuleUpdate` (`update_module` —
  update_list + `_load_non_installed_modules_manifest_terms` for the
  group_system users' languages — and `action_module_open`).
- ir_module/base_module_upgrade.rs: `BaseModuleUpgrade` (`get_module_list`,
  `_default_module_info`, `get_view` override with the "Upgrade Completed"
  arch (super() through `cx.call_super`), `upgrade_module_cancel`,
  `upgrade_module` (the unmet-dependencies SQL, the commit +
  `Registry::new_registry` + rollback), `config`).
- ir_module/base_module_uninstall.rs: `BaseModuleUninstall` (`_get_modules`
  through the typed `downstream_dependencies`, `_compute_impacted_module_ids`
  (the `(sequence, name)` sort), `_get_models`, `_compute_model_ids` (the
  `_get_external_ids()` mapping walk), `action_uninstall`).
- ir_module/report_irmodulereference.rs:
  `ReportBaseReportIrmodulereference` (`_object_find`, `_fields_find` —
  the sorted field descriptions; `_get_report_values` is a todo: the Python
  returns callables in the report context, a `Value` cannot carry them).
- 25 tests, no database: `backup`, `dedent` (against the interpreter's
  outputs), `html_escape`, STATES/DEP_STATES/ACTION_DICT, `defs()` order,
  `get_values_from_terp` + defaults (the `is not False` identity rule, the
  url fallback), the three `check_external_dependencies` messages + the apt
  hint, `_state_update`'s level guard, the model meta/fields/method
  registration shapes of all 8 models, the guarded-method wrapper
  (`check_admin_access` through a detached environment), `registry_method_fn`,
  `is_operational_error` (the OperationalError SQLSTATE mapping),
  `ids_tuple`/`strings_value`, `_search_depend` operator handling, the
  `_get_external_ids` mapping reader.

## Not ported (todo!() in code)
- module.rs `get_module_info` / `manifest_for_addon` — uses
  `odoo.modules.Manifest.for_addon` (ir_module.py:176, 1005) (unit
  modules-graph).
- module.rs `all_addon_manifests` — uses
  `odoo.modules.Manifest.all_addon_manifests` (ir_module.py:815) (unit
  modules-graph).
- module.rs `manifest_get_translations` — uses `Manifest.get_translations`
  (ir_module.py:1029) (unit modules-graph).
- module.rs `module_current_test` — uses `odoo.modules.module.current_test`
  (ir_module.py:613) (unit modules-graph).
- module.rs `create_categories` — uses `odoo.modules.db.create_categories`
  (ir_module.py:902) (unit modules-db).
- module/flows.rs `check_external_dependencies` — uses
  `Manifest.for_addon` + `check_manifest_dependencies` (ir_module.py:351)
  (unit modules-graph). The error texts are ported and tested
  (`external_dependency_message`); the Linux/`apt install` branch runs on
  the manifest and lands with it.
- module.rs `apply_description_images` — uses
  `lxml.html.document_fromstring().iterlinks()` (ir_module.py:184; no HTML
  tree parser in the workspace dependencies).
- module.rs `publish_string` — uses docutils `publish_string` with MyWriter
  (ir_module.py:210; no RST renderer). `MyFilterMessages` / `MyWriter`
  (ir_module.py:111-141) die with it. The FileNotFoundError fallback
  (`<pre><code>…</code></pre>` with escaping) is ported around it.
- module.rs `TranslationImporter` (new/load_file/imported_langs/save) — uses
  `odoo.tools.translate.TranslationImporter` (ir_module.py:1002, 1010, 1013,
  1016) (unit modules-translate).
- module.rs `get_po_paths` / `get_datafile_translation_path` — uses
  `odoo.tools.translate` (ir_module.py:1008, 1011) (unit
  modules-translate-io).
- module.rs `topological_sort` — `odoo_tools::misc::topological_sort` exists
  but takes an `indexmap::IndexMap` and neither the base crate nor the unit
  crate depends on indexmap (ir_module.py:917); everything around it
  (filter, the dependencies dict) is ported (unit: integrator adds the
  dependency or re-points the call).
- dependency.rs `all_dependencies`/`search_direct_deps` — uses
  `Records.web_search_read` (ir_module.py:1097; web/models/models.py:131,
  unit web-base-1).
- report_irmodulereference.rs `_get_report_values` — the Python returns the
  callables `findobj` / `findfields` in the report context
  (report_base_report_irmodulereference.py:40); the QWeb report engine does
  not exist yet (`_object_find` / `_fields_find` themselves are fully
  ported).
- `_check_parent_not_circular` (category.rs) is not a todo but needs
  `Records._has_cycle` (orm/models.py:5127 — not ported by the ORM yet); the
  call is dynamic (`recs.call("_has_cycle")`) and fails with the
  AttributeError equivalent until the ORM registers it.

## Dropped (no Rust equivalent needed)
- `MyFilterMessages` / `MyWriter` (ir_module.py:111-141) — docutils
  writer/transform classes; they only exist to feed `publish_string` (todo
  above).
- `warnings.warn(... DeprecationWarning)` of `upstream_dependencies`'s
  `known_deps` (ir_module.py:564) — replaced by a plain `log::warn!`; the
  parameter itself is accepted (as ids) and ignored, like the Python default.
- `assert (self.env.transaction.default_env or self.env).registry is ...` and
  `assert request.env.transaction is self.env.transaction`
  (ir_module.py:649-651) — the port's environments are immutable registry
  snapshots (see modules-loading.md); there is no rebind to assert.
- `button_upgrade`'s `known_deps` DeprecationWarning bookkeeping — same as
  upstream_dependencies.
- `_get_desc`'s `modules.Manifest` isinstance branch of `get_module_info`
  (ir_module.py:177) — in the port manifests travel as plain mappings and the
  branch returns them unchanged (implemented in `get_module_info`).
- `backup`'s `shutil.move` cross-device fallback — the port uses
  `std::fs::rename` (the backups stay on the same filesystem, like the
  Python `path~N` names imply).

## Deviations from the Python behaviour
- The `IrModuleModule` methods live in `module/computes.rs` / `flows.rs` /
  `manifest.rs` (theme split, the file-size guideline); the registration
  order and the Python method order are unchanged, and
  `downstream_dependencies` / `upstream_dependencies` are re-exported from
  `module.rs` (the path `module::downstream_dependencies` the uninstall
  wizard uses stays valid).
- `_FORCED_MODULES` (`button_uninstall`, ir_module.py:679) is a local const
  `["base"]` with a comment pointing at odoo-modules' own constant — the
  base crate has no odoo-modules dependency; see "For the integrator".
- `request.allowed_company_ids = self.env.companies.ids`
  (button_immediate_install, ir_module.py:491) is stored through
  `request.update_context({"allowed_company_ids": ...})` — the modern
  spelling the other addons use; the Python attribute assignment has no
  reader in odoo/http.
- `_button_immediate_function` after `Registry::new_registry` does NOT
  rebind `request.registry` (ir_module.py:652) — the port's `Request`
  re-reads the registries map (the ORM's `Registry::get_or_new`).
- `Registry.new(dbname, update_module=True)` (ir_module.py:647) maps to
  `Registry::new_registry(dbname, [], [], [], None, 15)` — the port has no
  `update_module` parameter; `new_registry` forces the update when the
  database has modules in the `to install` / `to upgrade` / `to remove`
  states, which is the condition the button flow relies on.
- `_state_update` keeps `ready_mods` (built, never read) as the Python does;
  the port silences the non-read warning with a `let _ =`.
- `button_uninstall`'s uninstallable set is sorted before joining (the
  Python iterates an unordered set); the message content is the same.
- `_update_countries`'s `module_memo_country` memo is populated per call
  instead of being mutated in the shared context (the port's contexts are
  cloned per environment) — a performance-only difference.
- `_update_dependencies` normalizes `auto_install_requirements` to an empty
  list when it is not an array (the Python `set(True)` of a boolean
  `auto_install` manifest would TypeError).
- `get_values_from_terp`'s `contributors` string value joins its characters,
  like the Python `', '.join(str)` does (kept for fidelity, untested shape).
- `_extract_resource_attachment_translations` returns an empty list (the
  Python is the empty generator `yield from ()`).
- `assert_log_admin_access` logs `origin = 'n/a'` when there is no request;
  inside a request it uses `request.remote_addr()` (`None` -> `'n/a'`).
- `psycopg2.OperationalError` maps to the SQLSTATE kinds
  `LockNotAvailable | QueryCanceled | DeadlockDetected | SerializationFailure
  | Connection* | AdminShutdown | OperatorIntervention`
  (`is_operational_error`, tested).
- literal string field defaults are written as `.default(v!("init"))` etc. —
  `FieldDef::default(&'static str)` means a *method name* in this port.

## Dependencies added
- none. `indexmap` would be needed to call the existing
  `odoo_tools::misc::topological_sort` (workspace dependency, missing from
  the crate and from the unit crate) — the call is a todo instead; see
  "For the integrator".

## For the integrator
- `FORCED_MODULES` in ir_module/module.rs — replace the local `["base"]`
  const with `odoo_modules::loading::_FORCED_MODULES` once the base crate
  may depend on odoo-modules (or through a hook), and thread the real
  `manifest_for_addon` / `all_addon_manifests` / `create_categories` /
  `current_test` / `get_translations` into the same-named private helpers
  of ir_module/module.rs (their bodies are single todos with the Python
  line numbers).
- `_update_translations` — either add `indexmap = { workspace = true }` to
  crates/addons/base/Cargo.toml and replace the `topological_sort` helper
  with `odoo_tools::misc::topological_sort` over an `IndexMap`, or port a
  Vec-based variant upstream.
- `Records._has_cycle` (orm/models.py:5127) — not registered by the ORM;
  `IrModuleCategory._check_parent_not_circular` calls it by name.
- `Records.web_search_read` (web/models/models.py:131, unit web-base-1) —
  fills `IrModuleModuleDependency.all_dependencies`.
- `TranslationImporter` / `get_po_paths` / `get_datafile_translation_path`
  (units modules-translate / modules-translate-io) — fill the stub methods
  of ir_module/module.rs.
- docutils (RST) and lxml (HTML tree) have no Rust equivalent in the
  workspace: `_get_desc`'s `publish_string` / `apply_description_images`
  stay todos until a renderer/parser is chosen; the
  `<pre><code>` fallback is already ported.
- `_get_report_values` (report_irmodulereference.rs) — the report context
  needs the QWeb report engine (the `findobj` / `findfields` callables);
  `_object_find` / `_fields_find` are ready.
- `Registry::new` / `button_*_immediate_*` paths run under
  `block_on_registry` semantics (see modules-loading.md): `Registry::new`
  blocks; the port here calls the async `new_registry` directly from the
  async method bodies.
