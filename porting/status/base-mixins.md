# base-mixins
- Crate: odoo_addon_base (`crates/addons/base/src/models/mixins.rs` + `src/models/mixins/`)
- Source: `base/models/ir_binary.py`, `avatar_mixin.py`, `image_mixin.py`, `ir_embedded_actions.py`,
  `clearing_label.py`, `properties_base_definition.py`, `properties_base_definition_mixin.py`,
  `website.py`, `ir_asset.py`
- Status: complete (with the `todo!()` gaps listed below)
## Ported
- mixins.rs: entry — submodule declarations + `defs()` (all 9 classes in Python file order).
- mixins/ir_binary.rs: `IrBinary` (`_find_record` full; `_placeholder` full via `file_open`;
  `_get_filename_from_record`'s `common_fields` rule as the tested helper
  `matches_common_filename_field`; the four Stream-returning methods keep their signature with a
  `todo!`).
- mixins/avatar_mixin.rs: `get_random_ui_color_from_seed` / `generate_text_avatar_svg`
  (sha512 call site is a `todo!`; the digest→color selection is fully implemented and tested),
  `AvatarMixin` abstract model (5 avatar Image fields + computes with the `@api.depends(lambda…)`
  resolved to `["name", "image_*"]`, `_compute_avatar`, `_avatar_generate_svg`,
  `_avatar_get_placeholder_path`/`_avatar_get_placeholder`, `_get_avatar_128_access_token`).
- mixins/image_mixin.rs: `ImageMixin` abstract model (image_1920 + 4 stored related resized
  fields with their max_width/max_height), tested.
- mixins/ir_embedded_actions.rs: `IrEmbeddedActions` (fields, 2 `models.Constraint` — names
  derived from the attribute names as Python `__set_name__` does —, `create` (create_multi) with
  the name-default + python_method/action_id conflict resolution (tested),
  `_compute_display_name`, `_compute_is_deletable` (tested prefix rule), `_compute_is_visible`,
  `_unlink_if_action_deletable` (@api.ondelete), `_get_readable_fields`).
- mixins/clearing_label.rs: `ClearingLabel` (fields, `_compute_display_name` with
  `depends_context('formatted_display_name')`; the formatted name is a tested helper).
- mixins/properties_base_definition.rs: `PropertiesBaseDefinition` (fields, UNIQUE constraint,
  `_compute_display_name`, `_check_properties_field_id` constrains (tested message), `write`
  (AccessError), `_get_definition_for_property_field`, `_get_definition_id_for_property_field`
  with `@api.ormcache("model_name", "field_name", cache='stable')`).
- mixins/properties_base_definition_mixin.rs: `PropertiesBaseDefinitionMixin` (Properties field
  with its `definition`, the compute+search many2one (`compute_sudo`, `exportable=False`),
  `_compute_properties_base_definition_id`, `_search_properties_base_definition_id` (tested
  TRUE/FALSE rule), `create` (create_multi)).
- mixins/website.rs: `Website` (`models.CachedModel` → registers `cached_model_methods()` +
  `set_cached_spec` computed with the `_cached_data_fields` property rule (tested), `_cached_data`
  override as a `call_super` (the ormcache-bypass hack), `_compute_domain_punycode`,
  `_default_company_id`; ports of `urlparse().hostname`, `str.encode('idna')` and RFC 3492
  punycode — all tested against Python ground truths).
- mixins/ir_asset.rs: `fs2web`, `can_aggregate`, `is_wildcard_glob` (tested), directive constants,
  `AssetPaths`/`AssetPathEntry` (index/append/insert/remove/_raise_not_found, tested),
  `IrAsset` (fields incl. the 7-directive selection; `_get_asset_params`, `_get_asset_bundle_url`,
  `_parse_bundle_name` (tested against Python semantics), `_get_asset_paths`,
  `_get_related_assets` (`with_context(active_test=False).sudo().search(order='sequence, id')`),
  `_get_related_bundle`, `_get_active_addons_list`, `_topological_sort` (sort key + topological
  DFS tested; see the duplicate note below), `_get_installed_addons_list`
  (`registry._init_modules` ∪ `config.server_wide_modules`), `_get_paths` (structure implemented,
  manifest/glob steps are `todo!`s), `_process_command` (tested)).
- Tests: 35 `#[test]`s, all passing; expectations against Python ground truths (sha512 vectors of
  `base/tests/test_avatar_mixin.py`, idna/punycode/urlparse vectors computed with CPython,
  `base/tests/test_ir_asset.py` semantics where DB-free).
## Not ported (todo!() in code)
- `IrBinary._record_to_stream` / `_get_stream_from` / `_get_image_stream_from` /
  `_get_placeholder_stream` — return `odoo.http.Stream`; the odoo-http crate is not a dependency
  of the base crate (`ir_binary.py:65,116,184,289`).
- `IrBinary._get_filename_from_record` — takes a `models.BaseModel` argument, which cannot cross
  `Records::call` (contract §14); the pure condition is implemented+tested as
  `matches_common_filename_field` (`ir_binary.py:105`).
- `avatar_mixin.get_random_ui_color_from_seed` — needs `hashlib.sha512`; the `sha2` crate is not
  among the base crate's dependencies (`avatar_mixin.py:10`). `generate_text_avatar_svg` and
  `_avatar_generate_svg` call it and therefore panic at runtime too.
- `ir_asset._glob_static_file` — needs Python `glob.glob(recursive=True)`; the `glob` crate is not
  among the base crate's dependencies (`ir_asset.py:46`).
- `ir_asset` manifest lookups: `manifest_assets` (`ir_asset.py:182`,
  `Manifest.for_addon(…)._Manifest__manifest_cached['assets']`), `addon_manifest_paths`
  (`ir_asset.py:333`, `Manifest.for_addon(addon, display_warning=False)`), `module_manifests`
  (`ir_asset.py:284`, `Manifest.for_addon` + `ir.module.module.get_values_from_terp`) — all
  `(unit modules-loading)`; `Odoo.modules.Manifest` belongs there.
- `PropertiesBaseDefinitionMixin._compute_sql_properties_base_definition_id` — the
  `compute_sql=` field parameter and the `odoo.tools.SQL` return have no slot in `FieldDef`
  (`properties_base_definition_mixin.py:31`).
## Dropped (no Rust equivalent needed)
- `IrBinary._get_stream_from`'s per-call validation messages — inside the todo'd Stream methods.
- `Website._clear_cache_name = 'default'` and `IrAsset._clear_cache_name = 'assets'` /
  `_allow_sudo_commands = False` — class attributes of the cached-model/registry-cache machinery
  with no slot in `ModelMeta`/`CachedSpec` (the `_cached_data` ormcache flag does carry
  `cache='default'`; the 'assets' cache exists in `registry._REGISTRY_CACHES`).
- `ClearingLabel._rec_names_search = ('name', 'country_id')` — `ModelMeta` carries only
  `_rec_name`.
- `ir_asset` `@tools.conditional('xml' not in tools.config['dev_mode'], …)` — the conditional
  decorator is not ported; the ormcache('assets') flag is always applied.
## Deviations from the Python behaviour
- `avatar_mixin`: the `BinaryBytes` filenames (`avatar_{initial}.svg`, `avatar.svg`) are dropped
  on conversion to `Value::Binary` (the port's `Value` carries bytes only).
- `avatar_mixin._avatar_generate_svg` seed: `create_date.timestamp()` reads the naive datetime as
  local time (like Python); a DST-gap instant falls back on UTC.
- `ir_binary._find_record` MissingError message: Python interpolates the builtin `id` by mistake
  (`res_id=id`); the port formats `res_id`.
- `ir_binary` token helpers pass `field_name=''` where Python hashes `None` (the odoo-tools
  signature takes `&str`).
- `properties_base_definition_mixin._search_…`: Python returns `NotImplemented` for operators
  other than `'in'` (which the ORM refuses); the port raises an internal error. `Domain.TRUE` /
  `Domain.FALSE` are returned as their canonical list forms `[[1,"=",1]]` / `[[0,"=",1]]`.
- `ir_asset`: `_fill_asset_paths` and `_process_path` stay associated functions (their
  parameters — `AssetPaths`, `seen`, `addons` — cannot cross `Records::call`); the registered
  `_get_asset_paths` returns the entries as `Value` tuples where the `EXTERNAL_ASSET` sentinel is
  the marker string `EXTERNAL_ASSET` (`EXTERNAL_ASSET_MARKER`).
- `ir_asset`: paths are kept unix-style end to end (`os.path.normpath/join` ported as
  `normpath`/`slash_join` on `/`), so `fs2web` conversions are no-ops on a unix host; on Windows
  the behaviour matches Python (`os.path.sep == '\\'`).
- `ir_asset._topological_sort`'s DFS duplicates `odoo_tools::misc::topological_sort` because that
  function takes an `indexmap::IndexMap` and `indexmap` is not a base-crate dependency; the
  algorithm is the same (tested).
- `website._cached_data_fields`: Python computes it per access as a property of the composed
  class; the port computes the same list over (magic base + log-access + website fields) with the
  composition's store/prefetch derivations applied, and registers it once as the `CachedSpec` in
  `defs()`.
- `website` `_compute_domain_punycode`: `urlparse().hostname`, `str.encode('idna')` and punycode
  are small faithful ports (tested); `UnicodeError` branches become internal errors that the
  compute treats as the Python `except UnicodeError` branch.
## Dependencies added
- None (the crate's existing dependencies were used; missing ones are listed under
  "Not ported": `sha2` for sha512, `glob` for `_glob_static_file`, plus `odoo-http` for the
  Stream methods — all to be added to `crates/addons/base/Cargo.toml` by the integrator).
## For the integrator
- Add to `crates/addons/base/Cargo.toml` (below the marker): `sha2 = { workspace = true }`,
  `glob = "0.3"` (workspace member `odoo` already uses it), and `odoo-http` (path
  `../../core/odoo-http`) for the four `Stream`-returning `ir.binary` methods — then replace
  their `todo!` bodies (call sites: `web-ctl-binary`, `avatar`/`image` HTTP endpoints).
- Replace the three manifest-lookup `todo!`s in `mixins/ir_asset.rs` with
  `odoo.modules.Manifest` calls (unit modules-loading): `manifest_assets`, `addon_manifest_paths`,
  `module_manifests`.
- Replace `_compute_sql_properties_base_definition_id`'s `todo!` once `FieldDef` supports
  `compute_sql=` and the `SQL` compute path exists.
- Wire the ormcache dispatch (`Records::call` currently panics on ormcache-flagged methods):
  `_get_definition_id_for_property_field` ('stable'), `_get_asset_paths` ('assets'),
  `_topological_sort` / `_get_installed_addons_list` ('default'), website `_cached_data`
  ('default').
- `ir.embedded.actions.groups_ids` was declared with the implicit relation table name
  `ir_embedded_actions_res_groups_rel`; check it against the composed m2m default when the
  schema is generated.
- The `CachedSpec` of `website` is registered as a side effect of `defs()`; if the registry gains
  a per-model hook for `CachedModel` specs, move it there.


## Integration pass (base-integration)
Integration pass: the `_compute_sql` hook todos keep precise reasons (the ORM has the ComputeSqlSpec slot but no consumer and SQL has no token).
