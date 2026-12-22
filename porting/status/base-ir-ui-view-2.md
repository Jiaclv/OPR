# base-ir-ui-view-2
- Crate: `crates/addons/base` (odoo_addon_base)
- Source: `addons/base/models/ir_ui_view.py` L1460–2807 — `IrUiView` part 2
  (methods whose `def` is in the range) and `ResetViewArchWizard`
- Status: partial — every symbol of the range is ported and compiles; the
  postprocessing/validation entry points stop at the first statement that
  needs the `NameManager` (unit base-ir-ui-view-base), a `SetDefinitions`
  return (res.groups, unit base-access) or an etree-returning method
  (unit base-ir-ui-view / base-ir-ui-view-base)

## Ported
- `ir_ui_view_2.rs`: entry — file constants (`MOVABLE_BRANDING`,
  `VIEW_MODIFIERS`, `QUARTER_PERIODS`, `RELATIVE_PERIODS`, `COMP_REGEX`),
  shared helpers (`att_names`, `ref_re`/`view_refs`, the `view_error` /
  `log_view_warning` dynamic-call shims, `field_description_searchable`),
  `NodeInfo` (the `node_info` dict), `IrUiView2` (pure
  `ModelMeta::extending(&["ir.ui.view"])` extension) and `defs()`
- `ir_ui_view_2/postprocess.rs`: `_postprocess_view` (real prologue + todo),
  `_get_access_groups` (real, takes `&SetDefinitions`), `_add_missing_fields`
  (todo), `_postprocess_on_change` (real), `_get_x2many_missing_view_archs`
  (real until the `_get_view` gap), `_postprocess_attributes`, all
  `_postprocess_tag_*` (form/groupby/card/search/kanban/list real;
  field/label/filter partially real; calendar todo), `_editable_node` +
  `_editable_tag_*`, `_onchange_able_view*`, `_modifiers_from_model`, and the
  Rust stand-in of the `getattr` dispatch
- `ir_ui_view_2/validation.rs`: `_validate_view` (real prologue + todo), all
  `_validate_tag_*` (form/list/graph/search/field/filter/button/groupby/
  searchpanel/label/page/img/a/ul/div real; calendar todo), `_check_dropdown_menu`,
  `_check_progress_bar`, `_is_qweb_based_view` (registered), `_validate_attributes`,
  `_validate_classes`, `_validate_data_icon_accessibility`,
  `_validate_qweb_directive`, `_validate_expression`,
  `_validate_domain_identifiers`, `_check_field_paths` (fully real)
- `ir_ui_view_2/branding.rs`: `_read_template_keys`, `render_public_asset`,
  `_render_template`, `_validate_custom_views`, `_validate_module_views`,
  `_create_all_specific_views`, `_get_specific_views`, `_load_records_write`
  (calls `super()`), `_load_records_write_on_cow` (all registered),
  `_get_view_etrees` (todo), `_contains_branded`, `_pop_view_branding`,
  `distribute_branding` (fully real), `is_node_branded`
- `ir_ui_view_2/wizard.rs`: `ResetViewArchWizard` — full class (fields +
  `default_get`, `_compute_arch_diff`, `reset_view_button`)
- 36 tests, no database: the `distribute_branding` cases of
  `TestTemplating` (test_ir_ui_view.py:1093–1905, archs rebuilt through
  `apply_inheritance_specs` with the branding `inherit_branding` would set),
  `CompRegexTest` (test_ir_ui_view.py:5392), the raise/warning message paths of
  the validators, `default_get`. The fixture (`ir_ui_view_2/testutil.rs`)
  registers stubs for the sibling units' methods `_raise_view_error` /
  `_log_view_warning` and drives async code with a minimal `block_on`
  (the unit crate has no async runtime dependency)

## Not ported (todo!() in code)
All are call-site gaps, each message names the Python line and the unit that
unblocks it:
- `_postprocess_view` — `res.groups._get_group_definitions()` returns a
  `SetDefinitions`, not expressible as `Ret` (ir_ui_view.py:1476, unit
  base-access); the rest of the body needs NameManager (unit base-ir-ui-view-base)
- `_get_access_groups` — real, but its `group_definitions` parameter has the
  same `Ret` gap on its callers
- `_add_missing_fields` — NameManager (ir_ui_view.py:1566)
- `_get_x2many_missing_view_archs` — `Base._get_view` returns `(etree, view)`
  (ir_ui_view.py:1663, unit base-ir-ui-view-base)
- `_postprocess_tag_calendar` — NameManager.has_field (1679)
- `_postprocess_tag_field` — field.groups → SetDefinitions (1697),
  NameManager.parent + x2many archs (1704), must_have_fields (1720/1722/1726/1728),
  has_field (1738)
- `_postprocess_tag_groupby` — has_field (1755)
- `_postprocess_tag_label` / `_postprocess_tag_filter` — field.groups →
  SetDefinitions (1774/1781)
- `_postprocess_tag_kanban` — `Base._get_view` (1793)
- `_validate_view` — SetDefinitions (1870); the prologue (root tag check,
  model check) is real
- `_validate_tag_calendar` — has_field (1963)
- `_validate_tag_field` — SetDefinitions (1993), must_have_fields (2016),
  NameManager.field_info (2027), has_field (2034)
- `_validate_tag_button` — `inspect.signature(func).bind()` has no port
  equivalent (2111); `NameManager.must_exist_action` / `has_action`
  (2116/2118, unit base-ir-ui-view-base). The existence and private-method
  checks are real
- `_validate_tag_groupby` — has_field (2151)
- `_validate_tag_label` — must_have_name (2178)
- `_validate_attributes` — must_have_fields (2257) and
  `tools.view_validation.get_dict_asts`, not ported in odoo-tools (2258);
  decoration-* (2288). All other branches are real
- `_validate_expression` — must_have_fields (2467); the syntax-error path is real
- `_validate_domain_identifiers` — must_have_fields (2477); `_check_field_paths`
  is real
- `_load_records_write_on_cow` — needs the pool attribute
  `website_views_to_adapt` (2719; consumed by
  website/models/ir_module_module.py:489)
- `_compute_arch_diff` — `odoo.http.request` cookies (2797) — kept as a lazy
  closure so the falsy-`diff_to` path stays testable
- `_get_view_etrees` — `self._get_combined_archs()` returns lxml trees
  (2522, unit base-ir-ui-view)

## Dropped (no Rust equivalent needed)
- the `getattr(self, f"_postprocess_tag_{tag}")` / `_validate_tag_*` /
  `_editable_tag_*` dispatch — replaced by the Rust `match` dispatchers
  (`dispatch_postprocess_tag`, `dispatch_validate_tag`); the tag helpers stay
  plain functions because their Python signatures carry lxml nodes and
  NameManager objects that the `Value` calling convention cannot carry
- the "Search tag requires at least one field element" warning of
  `_validate_tag_search` (ir_ui_view.py:1970): Python's
  `not node.iterdescendants(tag="field")` is always false (iterator
  truthiness), so the warning never fires in Python; the port mirrors that

## Deviations from the Python behaviour
- where Python passes `name_manager` and only uses `.model` (the model
  recordset), the port passes the model recordset; every other NameManager use
  is a `todo!`
- the `node_info` dict is the `NodeInfo` struct; the `'name_manager'` entry is
  not carried (see the todos)
- `_description_searchable` (orm/fields.py:1030) is re-derived locally from
  `FieldDef` (`store || search || related&&store`); the port's `store=None`
  means "the default" (true except for computed fields)
- `ref_re` (ir_ui_view.py:49): the Python pattern uses quote backreferences,
  which the `regex` crate does not support — the quotes are captured and
  compared after the match (same accepted/rejected strings)
- `_postprocess_on_change`: the field→nodes map is keyed by
  (model name, field name) instead of field object identity;
  `_has_onchange` is the ORM's typed wrapper (field defs) — fields of other
  models can never be dependencies, like in Python
- `default_get`: `view_ids and view_ids[0]` keeps `[]` (falsy) when empty,
  like Python
- `_load_records_write_on_cow` receives the cow view as ids (the calling
  convention cannot carry a recordset argument)
- `_validate_tag_field`'s "does not exist" branch todos on
  `NameManager.field_info` instead of checking it
- logging goes through `odoo::logging::Logger` (the `log` crate is not a
  dependency of the unit builds)

## Dependencies added
- none (the unit uses `odoo`, `odoo-tools`, `odoo-orm`, `regex` from the
  crate's existing dependency list)

## For the integrator
- `NameManager` (unit base-ir-ui-view-base): re-add the `name_manager`
  parameter to the postprocess/validation functions and replace every `todo!`
  marked "uses NameManager…" (each message names the Python line); the stack
  loops of `_postprocess_view` / `_validate_view` are restored from the
  Python source at the same time
- `res.groups._get_group_definitions()` (unit base-access) returns a
  `SetDefinitions`: decide how it crosses the calling convention (a typed
  wrapper or a new `Ret` payload), then un-todo the call sites and wire
  `_get_access_groups`
- etree-returning methods (`Base._get_view`,
  `IrUiView._get_combined_archs`) need a non-Value channel — the call sites
  are `_get_x2many_missing_view_archs`, `_postprocess_tag_kanban`,
  `_get_view_etrees`
- `get_dict_asts` is missing in odoo-tools (`tools/view_validation.py`) —
  implement it there, then un-todo the `context` branch of
  `_validate_attributes` (ir_ui_view.py:2258–2273)
- add `website_views_to_adapt` to the `Registry` (or a side-channel) for
  `_load_records_write_on_cow`
- wire the `odoo.http.request` cookies into `dark_color_scheme_from_request`
  (wizard.rs) for the dark diff rendering
- `_raise_view_error` / `_log_view_warning` (unit base-ir-ui-view): this unit
  calls them dynamically with `(message, serialized node)` positional
  arguments via the `view_error` / `log_view_warning` shims
  (ir_ui_view_2.rs) — align that unit's registered signatures with this shape
  or adjust the shims (single place)
- polymorphic overrides: `_is_qweb_based_view` is registered (overridden by
  mail, web_gantt, web_hierarchy, web_map); `distribute_branding`,
  `is_node_branded`, `_contains_branded` (web_studio) are plain functions —
  decide an override mechanism if web_studio needs one
- constants/helpers duplicated from the file header owned by unit
  base-ir-ui-view: `MOVABLE_BRANDING`, `VIEW_MODIFIERS`, `QUARTER_PERIODS`,
  `RELATIVE_PERIODS`, `COMP_REGEX`, `att_names`, `ref_re`/`view_refs`
  (ir_ui_view.py:33–70, 1119–1131) — hoist a single copy after integration
- registered by this unit on `ir.ui.view`: `_read_template_keys`,
  `render_public_asset`, `_render_template`, `_validate_custom_views`,
  `_validate_module_views`, `_create_all_specific_views`,
  `_get_specific_views`, `_is_qweb_based_view`, `_load_records_write`,
  `_load_records_write_on_cow`; plus the full `reset.view.arch.wizard`
  (`_validate_custom_views` / `_validate_module_views` are already called
  dynamically by the committed odoo-modules with Value arguments — signatures
  match)


## Integration pass (base-integration)
Integration pass: the NameManager is threaded through `_postprocess_view` / `_validate_view` and every tag helper (the NodeInfo carries `name_manager`, see base-integration.md); the group-definitions todos are wired over `res_groups::set_definitions_from_value`; the x2many/kanban arch fetches use `default_view` + `get_combined_arch_string`; `_search_model_data_id` returns the Query token. The fixture tests assert the traversal boundary instead of the removed todo panics.
