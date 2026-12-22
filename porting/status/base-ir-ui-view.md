# base-ir-ui-view
- Crate: odoo_addon_base (`crates/addons/base/src/models/ir_ui_view.rs` + `ir_ui_view/` submodules)
- Source: `odoo/addons/base/models/ir_ui_view.py` L67-1459 (`IrUiViewCustom`, module-level
  helpers, `IrUiView` part 1: fields + every method whose `def` is in the range)
- Status: partial (complete for its range; several bodies carry `todo!()` for
  cross-unit dependencies, listed below)

## Ported
- `ir_ui_view.rs`: `IrUiViewCustom` ModelDef (meta + fields); `IrUiView` ModelDef part 1 —
  meta (`_description`, `_order`, the two `models.Constraint` as SQL constraints
  `inheritance_mode` / `qweb_required_key`), all 23 fields of L153-219, and the
  registrations of every method of L146-1459 (working bodies or `todo!()` wrappers); `defs()`.
- `ir_ui_view/module_level.rs`: `att_names`, `ref_re` (`REF_RE` + `ref_re_captures`),
  `TRANSLATED_ATTRS_RE`, `WRONGCLASS`, `get_view_arch_from_file` (+ `rename_root_tag`, the
  port of `node.tag = ...` on a root element). Tests: att_names, the three regexes,
  template/missing/suffixed-xmlid file lookups.
- `ir_ui_view/compute.rs`: `_compute_arch` (+ `resolve_external_ids`), `_inverse_arch`,
  `_compute_arch_base`, `_inverse_arch_base`, `reset_arch`, `_compute_model_data_id`,
  `_search_model_data_id` (free `search_model_data_id_domain`), `_compute_model_id`,
  `_inverse_compute_model_id`, `_compute_invalid_locators` (sync core
  `invalid_locators_core`), `_compute_xml_id`, `_compute_defaults`,
  `_compute_warning_info` (todo at `_postprocess_view`). Tests: the `%(xmlid)s` regex.
- `ir_ui_view/validate.rs`: `_valid_inheritance` (sync free `valid_inheritance`),
  `_check_xml` (inheritance resolution, primary-extensions/upgrade filtering,
  qweb short-circuit), `check_view_xml_validate` (the attrs/states ban + `valid_view`
  half of the second try block), `_check_groups`, `_check_000_inheritance`,
  `_validate_xml_encoding`. Tests: encoding declaration refusal (L2245 of
  `base/tests/test_ir_ui_view.py`), attrs/states refusal, invalid-view wrapping,
  clean-arch pass.
- `ir_ui_view/crud.rs`: `create` (type inference from the root tag, name/arch_prev
  defaults, `_compute_defaults` round-trip, partial revalidation), `write`
  (arch_updated, customization drop, arch_prev, revalidation), `unlink` (cascade
  emulation), `_update_field_translations` (super with `no_save_prev`), `copy_data`.
- `ir_ui_view/inherit.rs`: `default_view`, `_get_default_view_domain`,
  `_get_inheriting_views_domain`, `_get_filter_xmlid_query` (free fn returning `SQL`),
  `_get_inheriting_views` (recursive CTE; todo at the cache fill),
  `_filter_loaded_views`, `_check_view_access`, `_raise_view_error`,
  `_log_view_warning`, `getpath` (lxml `getroottree().getpath`), `locate_node`
  (free `locate_node_xml`), `inherit_branding` (free `inherit_branding_xml`),
  `_add_validation_flag` (free `add_validation_flag_xml`), `apply_inheritance_specs`
  (free `apply_inheritance_specs_sync`), `_combine` (free `combine_view_arch` +
  `combine_loop` over the `CombineView` tree), `get_combined_arch`
  (`get_combined_arch_string`), `_get_combined_arch` / `_get_combined_archs`
  (`get_combined_archs_strings`), `_get_view_refs` (free `get_view_refs_of`), and the
  shared `ViewInfo`/`view_info` prefetch. Tests: getpath shapes, locate_node matches
  (TestNodeLocator expectations), branding of t-field vs plain nodes, `_get_view_refs`,
  combine queue ordering (extensions before primary).
- `ir_ui_view/template.rs`: `_raise_error`, `_get_cached_template_prefetched_keys`,
  `_get_template_minimal_cache_keys`, `_get_cached_template_info`, `_get_template_view`,
  `_get_template_domain` (free `get_template_domain`), `_get_template_order`,
  `_fetch_template_views`, `_clear_preload_views_cache_if_needed` (todo),
  `_preload_views` (todo).

## Not ported (todo!() in code)
- `get_view_arch_from_file`, record branch — needs `convert._fix_multiple_roots`
  (ir_ui_view.py:110) (unit modules-loading).
- `_compute_arch` — needs `StoredTranslations._get_translation_dictionary` +
  `Field.translate` (ir_ui_view.py:252) (unit modules-translate).
- `_inverse_arch`, `create` — need `odoo.modules.module.get_resource_from_path`
  (ir_ui_view.py:268, 648) (unit modules-loading).
- `create`, `copy_data` — need `uuid.uuid4()` (ir_ui_view.py:637, 700); add the `uuid`
  crate to `odoo_addon_base/Cargo.toml`.
- `_compute_warning_info`, `postprocess_and_fields` — need `IrUiView._postprocess_view`
  (ir_ui_view.py:595, 1337) (unit base-ir-ui-view-2) and `NameManager`
  (unit base-ir-ui-view-base).
- `_check_000_inheritance` / `has_cycle` — `BaseModel._has_cycle` (orm/models.py:5127)
  is not ported in the ORM units yet.
- `_search_model_data_id` (registered form) — returns a domain holding a Query
  subselect (SQL), which cannot cross the `Value` boundary; the free
  `search_model_data_id_domain` has the faithful logic (ir_ui_view.py:319).
- `_get_filter_xmlid_query` (registered form) — returns an `SQL` object; free fn
  provided (ir_ui_view.py:733).
- `_get_inheriting_views` — the cache fill `Field._insert_cache`
  (ir_ui_view.py:797) (unit orm-records); the query itself is fully built.
- `_postprocess_access_rights` — needs
  `res.groups._get_group_definitions().from_key(...).matches(...)`
  (ir_ui_view.py:1363) (unit base-access); the `@model_access_rights` half
  (L1400-1419) is fully ported (`postprocess_model_access_rights_xml`).
- `_clear_preload_views_cache_if_needed` (L1275), `_preload_views` (L1289) —
  `self.env.cr.cache` has no accessor on the ported `Cursor` yet.
- Registered `todo!()` wrappers standing in for the lxml-element methods (the logic is
  the free functions named below): `_valid_inheritance` (L419), `locate_node` (L883),
  `inherit_branding` (L898), `_add_validation_flag` (L913), `apply_inheritance_specs`
  (L960), `_combine` (L986), `_get_combined_arch` (L1063), `_get_combined_archs`
  (L1067), `_get_view_refs` (L1119), `postprocess_and_fields` (L1322),
  `_postprocess_access_rights` (L1348), `_postprocess_debug_to_cache` (L1423),
  `_postprocess_debug` (L1450).
- `_check_xml` stops at the `_validate_view` call (ir_ui_view.py:505, unit
  base-ir-ui-view-2); the remaining checks of the block are the free
  `check_view_xml_validate`.

## Dropped (no Rust equivalent needed)
- `_hasclass` (L87) — shipped inside `odoo_tools::xml_utils::xpath` (the `hasclass`
  XPath function is registered there for every evaluation).
- `xpath_utils = etree.FunctionNamespace(None)` registration (L139) — same as above.
- `MOVABLE_BRANDING`, `VIEW_MODIFIERS`, `QUARTER_PERIODS`, `RELATIVE_PERIODS`,
  `COMP_REGEX` (L33-47) — only used by the methods of L1460-2807; unit
  base-ir-ui-view-2 defines them.
- `_raise_view_error`'s `from_exception` / `from_traceback` parameters — Python
  traceback chaining has no equivalent.
- `_allow_sudo_commands = False` (L78, L150) and `_clear_cache_name = 'templates'`
  (L151) — no `ModelMeta` slot; the ormcache users spell `"templates"` directly.

## Deviations from the Python behaviour
- Methods that take or return lxml elements cannot travel through the `Value`-based
  calling convention: their logic lives in pub free functions of the submodules and the
  registered form is a `todo!()` wrapper. The combined-arch functions return serialized
  strings; callers re-parse.
- The combine loop serializes + re-parses the combined arch between two inheriting
  views: the ported XML tooling moves spec nodes across documents, so the donor trees
  must outlive the result, which the borrow checker forbids across a loop without an
  arena. One extra parse per inheriting view; results identical.
- `ir_ui_view_tree_cut_off_view` in the context carries the view id (Python: a
  recordset); `_compute_invalid_locators` and `_combine` read the id.
- `_fetch_template_views` returns `{ref: {'id': …, 'error': …}}` with string keys
  (Python: `{ref: recordset | Exception}`, int and str keys mixed).
- `_get_cached_template_info`'s `_view` kwarg carries the view id (Python: a recordset).
- `TRANSLATED_ATTRS` is transcribed locally (the constant lives in the modules crate,
  `odoo_modules::translate_io::TRANSLATED_ATTRS`); keep in sync or re-point it.
- `ref_re` spells out the single/double-quoted alternatives (the `regex` crate has no
  backreferences, unlike Python `re`).
- `_raise_view_error` / `_log_view_warning` registered forms take a `line` keyword
  instead of the lxml `node`; the error context is a formatted suffix with the scalar
  fields (Python carries record objects in `err.context`); `node.sourceline` is always
  rendered as `null` (sxd keeps no source positions) — same for
  `_compute_invalid_locators` entries.
- `_get_combined_archs` rebuilds `check_view_ids` in the context with `with_context`
  (Python extends the shared list in place).
- `reset_arch` hard reset writes `arch_prev`/`arch_updated` as `null` (Python: `False`).
- The `models.Index` declarations `_user_id_ref_id` (L84) and `_model_type_inherit_id`
  (L575) are not carried: `ModelMeta` has no table-object slot (only `SqlConstraint`).
- `arch_db`'s `translate=xml_translate` parameter is not carried (callable lives in the
  modules crate); `model_id`'s `write_sequence=-10` has no `FieldDef` parameter.
- The unit crate has no `log` dependency, so `_logger.warning` goes through
  `odoo::logging::Logger::new("odoo.addons.base.models.ir_ui_view")`.

## Dependencies added
- None (the crate manifest already lists `odoo`, `odoo-tools`, `odoo-orm`, `serde_json`,
  `chrono`, `regex`, `unicode-normalization`; the `uuid` crate would be needed for two
  `todo!()` sites — see above).

## For the integrator
- Wire `IrUiView._validate_view` (unit base-ir-ui-view-2) into `_check_xml`
  (validate.rs, at the `check_view_xml_validate` todo comment), then call the free
  `check_view_xml_validate(&info, &combined_arch)` right after it (order matches the
  Python try block).
- Wire `_postprocess_view` (unit base-ir-ui-view-2) into `_compute_warning_info`
  (compute.rs `compute_warning`) and `postprocess_and_fields_xml`; `NameManager` comes
  from unit base-ir-ui-view-base.
- Add `uuid` to `odoo_addon_base/Cargo.toml` and replace the two `uuid.uuid4()` todos
  (create L637, copy_data L700).
- Add `odoo-modules` (or a re-export of `odoo_modules::convert`/`module`) to the crate
  and replace the `_fix_multiple_roots` (L110) / `get_resource_from_path` (L268, L648)
  todos.
- Replace the `StoredTranslations._get_translation_dictionary` + `Field.translate` todo
  in `_compute_arch` (L252) once the translation machinery is reachable.
- Fill the `_insert_cache` optimization in `_get_inheriting_views` (L797) when the ORM
  exposes `Field::_insert_cache`.
- Replace `has_cycle` when `BaseModel._has_cycle` (orm/models.py:5127) is ported.
- `Cursor::cache` accessor: needed by `_clear_preload_views_cache_if_needed` and
  `_preload_views` (L1275, L1289).
- res.groups group-definitions API (unit base-access): the first half of
  `_postprocess_access_rights` (L1357-1398).
- Reusable from this unit: `getpath`, `CombineView`, `combine_view_arch`,
  `apply_inheritance_specs_sync`, `add_validation_flag_xml`, `inherit_branding_xml`,
  `locate_node_xml`, `ViewInfo`/`view_info`, `field_or_null`, `raise_view_error`,
  `get_combined_arch_string` / `get_combined_archs_strings`, `get_view_refs_of`,
  `postprocess_debug_to_cache_xml`, `postprocess_model_access_rights_xml`,
  `get_filter_xmlid_query`, `search_model_data_id_domain` — the sibling units and web
  should call these instead of the registered `todo!()` wrappers.


## Integration pass (base-integration)
Integration pass: the two uuid todos are wired; `postprocess_and_fields_xml` and the group-filtering half of `postprocess_access_rights_xml` are implemented over the wired `_postprocess_view`; `_check_xml` / `_compute_warning_info` stop at their documented Send-boundary comments (the free functions are wired; a public odoo-orm block_on bridge is the missing piece); `has_cycle` calls `odoo_orm::models_misc::has_cycle`.
