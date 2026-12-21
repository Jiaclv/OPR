# modules-graph
- Crate: odoo-modules (unit crate: unit-modules-graph)
- Source: modules/module_graph.py, modules/module.py, modules/neutralize.py
- Status: partial (every symbol has a Rust home; three function bodies are
  `todo!()` pending units/crates that do not exist yet — modules-translate,
  the odoo-addons registry, and the Python packaging/importlib runtime)

## Ported
- module.rs (Python `Manifest` class + module-level helpers):
  - `is_module_name` (`MODULE_NAME_RE`), `MANIFEST_NAMES`, `README`,
    `odoo_addons_path` / `odoo_upgrade_path` (`odoo.addons.__path__` /
    `odoo.upgrade.__path__` as process globals), `initialize_sys_path`
    (data dir + addons_path + community dir; upgrade-path part incl. the
    legacy default),
  - `AddonManifest` (the Python `Manifest` object: `path` +
    `odoo_orm::addon::Manifest`), with `name()`, `get(key)` (`__getitem__`,
    derived keys included), `raw_value()`, `Display` (`__repr__`,
    `Manifest(name)`),
  - free functions standing in for the `Manifest` methods that read the file
    system/config: `manifest_from_path` (`_from_path`, with the
    `py_literal_eval` reading of `__manifest__.py` + `py_literal_to_object`
    / `py_literal_to_value` converters), `manifest_get_from_addons`
    (`_get_manifest_from_addons`, with the bounded manifest cache standing in
    for `lru_cache(10_000)`), `manifest_for_addon` (`for_addon`),
    `all_addon_manifests`, `manifest_addons_path`, `manifest_description`
    (README fallback), `manifest_version`, `manifest_icon`,
    `manifest_static_path`, `manifest_check_dependencies`
    (`check_manifest_dependencies`; the binaries part works),
  - `get_module_path`, `get_resource_from_path`, `get_module_icon`,
    `load_manifest` (`_load_manifest` minus the key normalization, which is
    `odoo_orm::addon::Manifest::from_manifest_dict`; this adds the
    invalid-version / incompatible-version installable handling),
    `get_manifest`, `get_modules`, `check_version`,
    `missing_dependency` (`MissingDependency`),
  - `pub use odoo_orm::addon::{adapt_version, default_manifest}` (do not
    redefine them),
  - 9 `#[test]`s, no database: module-name validation, `check_version`
    formats, `load_manifest` normalization + the invalid/incompatible version
    branches, `missing_dependency` message templates, and a file-system
    scenario against temporary addons dirs (manifest reading, derived keys,
    icons incl. the `test_ir_module.py` wrong-icon case, static_path,
    for_addon/get_module_path/get_manifest/get_modules/all_addon_manifests,
    get_resource_from_path, parse errors, invalid names, relative-path
    assert), `initialize_sys_path` additions, manifest cache.
- module_graph.rs: `GraphMode` (`Literal['load','update']`), `States` alias
  (the `STATES` literal set), `ModuleNode` (name, manifest, id, state, demo,
  installed_version, load_state, load_version, depends, plus the cached
  properties `order_name` / `depth` / `phase` and `demo_installable`),
  `ModuleNode::reset_cached_properties` (`tools.reset_cached_properties`),
  `ModuleGraph` (mode, `_modules`, `_cr`) with `contains` (`__contains__`),
  `get` (`__getitem__`), `len` (`__len__`), `iter` (`__iter__`, sorted by
  phase/depth/order_name), `extend`, `_imported_modules`,
  `_update_depends`, `_update_depth` (`except RecursionError` → dependency
  loop removal), `_update_from_database`, `_remove`,
  - 8 `#[test]`s, no database: load-mode depths/phases/iteration, test_
    module order_name/depth, the update-mode phase example and the
    new-dependency corner case of the module comment (both reproduced
    exactly), dependency-loop removal, missing-depends removal, recursive
    remove (+ KeyError shape), demo_installable, cache reset.
- neutralize.rs: `get_installed_modules` (topological_sort over the
  `ARRAY_AGG` dependency rows), `get_neutralization_queries`
  (`<module>/data/neutralize.sql`, FileNotFoundError suppressed),
  `neutralize_database`,
  - 2 `#[test]`s: query discovery/skip/strip and the read-error propagation
    (only `FileNotFoundError` is suppressed, like `contextlib.suppress`).

## Not ported (todo!() in code)
- `manifest_get_translations` — uses
  `translate.get_po_paths` / `get_translations_for_references`
  (unit modules-translate) (module.py:266-269); signature returns
  `IndexMap<field, IndexMap<lang, translation>>` like the Python dict.
- `check_python_external_dependency` — needs `packaging.Requirement` and
  `importlib.metadata` (querying installed Python packages); the Rust server
  has no Python runtime to query (module.py:617). Callers
  (`manifest_check_dependencies`) surface it as a `todo!` panic.
- `load_openerp_module` — Python imports `odoo.addons.<module>` and runs its
  manifest `post_load` hook; the Rust port needs the addon registry
  (`odoo_addons::...`, crate odoo-addons, above this crate) (module.py:527).

## Dropped (no Rust equivalent needed)
- `UpgradeHook` (module.py:117-140), the `odoo.addons.base.maintenance`
  alias modules, the `sys.meta_path` insert and the `_path_finder` freeze of
  `initialize_sys_path` (module.py:163-175) — Python import machinery; the
  Rust server has no import system. The path bookkeeping of
  `initialize_sys_path` IS ported (see Ported).
- `current_test: TestCase | None` (module.py:113) — unittest bookkeeping.
- `TYPED_FIELD_DEFINITION_RE` (module.py:103) — only used to explain a
  circular-import `AttributeError` inside `load_openerp_module`; it comes
  back with that function's port.
- `load_script(path, module_name)` (module.py:646) — imports and executes a
  Python script through importlib; no Python runtime in the port (per
  docs/PORTING_GUIDE.md §13).
- `__all__` of module.py — plain Rust `pub` items.

## Deviations from the Python behaviour
- `Manifest` is split: the normalized key/value data is
  `odoo_orm::addon::Manifest` (already in the ORM crate, unit orm-core) and
  the file-system lookups are the free functions of module.rs, carried by
  `AddonManifest` (path + manifest). See "For the integrator" for the
  per-method mapping.
- Manifest normalization runs eagerly at load time (`AddonManifest::new`),
  where Python's `Manifest.__manifest_cached` is a lazy cached_property:
  an invalid manifest surfaces when the module is *found* instead of when a
  key is first *read*. `ModuleNode.__init__` (`manifest.raw_value('')`) and
  every other consumer read the content immediately, so only `for_addon` /
  `get_manifest` callers that never touch the content observe the
  difference.
- `ModuleNode.depends` is an `OrderedSet<String>` of dependency names; the
  Python `OrderedSet[ModuleNode]` holds sibling objects owned by the graph.
  Node methods take `&ModuleGraph` where the Python node used its
  `module_graph` back-reference.
- The `cached_property` values are explicit cache fields (`RefCell`), reset
  by `ModuleNode::reset_cached_properties()` in `extend` (Python:
  `reset_cached_properties(module)`). A dependency loop makes
  `depth`/`phase` fail with the message of Python's `RecursionError`,
  detected by re-entry (`Cached::InProgress`) instead of a 1000-frame
  recursion limit — so only true loops are caught, never an acyclic chain
  deeper than Python's limit.
- `ModuleGraph::iter()` returns `OdooResult<Vec<&ModuleNode>>` (computing
  phase/depth/order_name is fallible), instead of an iterator.
- `ModuleGraph::new(cr, mode)` takes the mode explicitly (Python defaults to
  `'load'`); `ModuleNode::new(name)` is public like the Python `__init__`
  minus the graph argument.
- `_update_depends` on a node whose manifest is absent would raise KeyError
  out of `extend` in Python; the port gives it empty depends (unreachable:
  such nodes are already removed by `extend` as not installable).
- `demo` from the database: `NULL`/`false` become `false` (Python stores the
  raw value and reads it truthily — same observable behaviour).
- `_remove` on an absent module raises like Python's `KeyError` (message
  `KeyError: 'name'`, `OdooError::Internal`); `_update_depth` catches a
  dependency loop by matching that exact `RecursionError` message.
- `OdooError` has no `FileNotFoundError`: the invalid-module-name error of
  `Manifest.__init__` and `MissingDependency` are `OdooError::Internal`
  (`missing_dependency()` formats `{dependency}` / `{dependency!r}` like
  Python's `.format(dependency=...)`).
- `MODULE_NAME_RE` is spelled out (`is_module_name`): the regex crate
  refuses to compile `\w{1,256}` (`CompiledTooBig`); `\w` is approximated by
  `char::is_alphanumeric() || '_'` (Python `\w` also matches a few marks —
  no real module name differs).
- `_get_manifest_from_addons`'s `lru_cache(10_000)` is a `HashMap` that is
  cleared wholesale when it reaches the bound (only the bound is
  reproduced, not LRU eviction).
- `os.access(path, os.R_OK)` → `std::fs::metadata(path).is_ok()` (Windows
  has no read-permission bit to query).
- `odoo.addons.__path__` / `odoo.upgrade.__path__` are process-global
  `Vec<String>` accessors (`odoo_addons_path()` / `odoo_upgrade_path()`),
  seeded the way the Python namespace packages are (`addons_base_dir`,
  `<root>/upgrade`) and appended by `initialize_sys_path`.
- `tools.file_path`/`file_open` (odoo-tools) search `config.addons_path`
  instead of `odoo.addons.__path__`; `initialize_sys_path` appends exactly
  the configured directories, so manifest/icon/neutralize.sql lookups find
  the same files.
- `_from_path(path, env=None)`: the `env` (temporary-directory bookkeeping
  of `tools.file_open`) is not available at this layer; the Rust functions
  always pass `temporary_paths = []`. A caller that needs the temp-dir form
  can add the directory to the addons paths for the duration of the call.
- `ast.literal_eval` is `odoo_tools::cloc::py_literal_eval`; the manifest
  must be a dict literal with string keys (real manifests are; a dict with
  non-string keys is an `OdooError` instead of silently working).
- `get_manifest` returns `Option<AddonManifest>`: `None` is the empty dict
  the Python version returns when the manifest was not found; Python's
  derived-key mapping access goes through `AddonManifest::get` / the free
  functions.
- `get_module_icon` returns `OdooResult<String>` (the manifest lookup can
  fail on normalization) and treats any `tools.file_path` failure as the
  FileNotFoundError branch (the other failure modes cannot occur without
  `filter_ext`).
- neutralize: `get_neutralization_queries` returns
  `impl Iterator<Item = OdooResult<String>>` instead of a generator —
  `FileNotFoundError` on open is suppressed, a read error is yielded as an
  `Err`. `cursor.execute(query)` without parameters (no psycopg2
  interpolation) is `cursor.execute_raw(query)`, including for the
  `get_installed_modules` SELECT.
- Python keyword-only defaults (`ModuleGraph(cr, mode='load')`,
  `for_addon(..., display_warning=True)`, `_remove(..., log_dependents=True)`)
  are explicit arguments in Rust; callers must pass them.

## Dependencies added
- none: everything used (odoo, odoo-tools, odoo-orm, indexmap, once_cell,
  log, tempfile for tests) was already in
  crates/core/odoo-modules/Cargo.toml. `regex` is no longer used by these
  files (the module-name check is hand-rolled).

## For the integrator
- **Manifest method mapping** (odoo_orm::addon::Manifest ↔ module.rs free
  functions; move them into `odoo_orm::addon` or keep them here — note
  odoo-orm cannot depend on odoo-modules, but odoo::config / odoo_tools
  / odoo::sql_db are below it, so a move is possible if the ORM unit agrees;
  until then, callers use the free functions + `AddonManifest`):
  - `Manifest._from_path(path)` → `module::manifest_from_path(path)`
  - `Manifest.for_addon(name, display_warning)` → `module::manifest_for_addon`
  - `Manifest._get_manifest_from_addons(name)` → private
    `module::manifest_get_from_addons`
  - `Manifest.all_addon_manifests()` → `module::all_addon_manifests`
  - `Manifest.addons_path` → `module::manifest_addons_path(&addon)`
  - `Manifest.description` → `module::manifest_description(&addon)`
  - `Manifest.version` → `module::manifest_version(&addon)`
  - `Manifest.icon` → `module::manifest_icon(&addon)` (= `get_module_icon`)
  - `Manifest.static_path` → `module::manifest_static_path(&addon)`
  - `Manifest.get_translations(langs)` → `module::manifest_get_translations`
    (todo!() until modules-translate lands)
  - `Manifest.check_manifest_dependencies()` →
    `module::manifest_check_dependencies(&addon)`
  - `Manifest.__getitem__/raw_value/__iter__/__len__/__repr__` →
    `AddonManifest::get` / `::raw_value` / the `manifest` field / `Display`
  - `_load_manifest` → `module::load_manifest` wrapping
    `odoo_orm::addon::Manifest::from_manifest_dict`
- db.rs (unit modules-db) `todo!()` call sites can now be filled:
  - `initialize` (db.py:79): iterate `module::all_addon_manifests()`; each
    element gives `name()`, `manifest.category`, `manifest.installable`,
    `manifest.depends`.
  - `duplicate` (db.py:509) / `restore` (db.py:669): call
    `neutralize::neutralize_database(&cr).await`.
- unit modules-loading: `ModuleGraph::new(cr, GraphMode::Load|Update)`,
  `graph.extend(&names).await?`, `for package in graph.iter()?`, and the
  node fields (`package.name`, `package.id`, `package.state`,
  `package.manifest` as `Option<AddonManifest>` — Python's empty-dict case
  is `None`). `migration.rs` (MigrationManager) also takes the graph.
- `load_openerp_module` needs the addon registry (crate odoo-addons) to
  resolve `odoo.addons.<name>` → `AddonDef` and run `post_load`; after that,
  port the `TYPED_FIELD_DEFINITION_RE` circular-import hint from
  module.py:553-566 (Python `AttributeError` diagnosis, likely Dropped).
- `manifest_get_translations` should call modules-translate's
  `get_po_paths` / `get_translations_for_references` once that unit lands
  (module.py:266-274; keep the per-PO-path cache of
  `__manifest_translations`).
- `check_python_external_dependency` has no Rust equivalent (Python
  packaging/importlib); `manifest_check_dependencies` only checks the `bin`
  dependencies until someone decides what it means for a Rust addon.
- `odoo-tools` gap hit through this unit: `misc::file_path` searches
  `config.addons_path`, not `odoo.addons.__path__` (this unit owns the
  `__path__` port). Harmless today (same directories), but if a caller ever
  registers a directory only in `__path__` (never via config), file_open
  will not find its files.
- Session note: the unit scratch manifest had a generator bug at session
  start (no `odoo-orm` dependency although the shim was generated); the
  integrator regenerated it mid-session — `porting/tmp/units/modules-graph/Cargo.toml`
  now declares `odoo-orm = { path = "deps/odoo-orm" }` correctly.
