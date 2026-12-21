# base-ir-ui-view-base
- Crate: crates/addons/base
- Source: addons/base/models/ir_ui_view.py L2810-3699 (`class Base(models.AbstractModel)` extension, `class NameManager`)
- Status: complete

## Ported
- ir_ui_view_base.rs: entry module — the `Base` extension as `ModelMeta::extending(&["base"])`
  (`defs()` registers it; `NameManager` is a plain class, not registered), the `_date_name`
  constant, and a std-only `block_on` used by the tests (the unit crate has no tokio
  dev-dependency).
- ir_ui_view_base/base_methods.rs: all 23 methods of `Base` in file order — `_get_access_action`,
  `get_empty_list_help`, `view_header_get`, the 7 default view generators (`_get_default_*_view`,
  built with `odoo_tools::xml_utils::tree`), `get_views`, `_get_view`, `_get_view_postprocessed`,
  `_get_view_cache_key`, `_get_view_cache` (ormcache "templates" flag with the Python key
  expression kept verbatim), `get_view`, `_get_view_fields`, `_get_view_field_attributes`,
  `get_formview_id`, `get_record_default_action`, `_get_records_action`, `_onchange_spec`,
  `_get_fields_spec` — plus the field-description helpers (`_description_searchable` /
  `_description_groupable` shortcuts) and tests ported from
  `addons/test_base/tests/test_orm/test_views.py` (`TestDefaultView`: default form/binary/calendar
  views, exact expected XML).
- ir_ui_view_base/name_manager.rs: the `NameManager` class (`Arc<Mutex<..>>` handles, see
  Deviations): `new` / `with_definitions`, `field_info` (cached property), `has_field`,
  `has_action`, `must_have_fields` (with `parent.` forwarding), `must_have_name`,
  `must_exist_action`, `must_exist_group`, `_get_field_groups`, `check` (all validation rules:
  used-names cross-check, unknown available fields, must-exist actions/groups, composed names,
  `select='multi'`, the `false`/`true` deprecation warning, the missing-fields group analysis),
  `_error_message_group_inconsistency` (full English HTML message), `update_available_fields`,
  `get_missing_fields` — plus the `NodeRef` / `NodeInfo` / `FieldEntry` / `UsedField` helper types
  and their accessors. Tests cover every validation rule with the messages of the Python source
  (the `ir.ui.view` error helpers are stubbed on the fixture registry).

## Not ported (todo!() in code)
- (none — every symbol of the assigned range is implemented; there is no `todo!()` in the unit)

## Dropped (no Rust equivalent needed)
- `NameManager.__init__` dead locals: none; but `get_missing_fields` computes the root name
  manager (`parent = self; while parent.parent: ...`) and never uses it — dead code in the Python
  source, not ported.
- `frozendict` wrappers of `_get_view_cache` (Python wraps the result to freeze it); the port
  returns plain objects/arrays.
- `tools.conditional('xml' not in config['dev_mode'], ...)`: the ormcache flag is registered
  unconditionally (the dispatcher owns the cache; dev_mode wiring belongs to the ORM).
- `@api.returns` / `Markup` class: the messages are plain `String`s (the RPC layer escapes).

## Deviations from the Python behaviour
- **Arch crossing method boundaries is XML text.** Python passes lxml elements
  (`_get_view` returns an etree, `postprocess_and_fields` takes one, `_postprocess_access_rights`
  / `_postprocess_debug` mutate one). The port's dynamic `call` API can only carry `Value`s and
  the `sxd-document` node handles are `!Send` (they cannot be held across `.await`), so a view
  architecture travels as its serialized XML string (`Value::Str`) and is parsed where tree
  surgery happens. This is the convention other view units should follow.
- `_get_view` returns `(arch, view_id)` as a two-element array (Python returns a tuple with the
  view *recordset*); `_get_view_postprocessed` takes the view id (`Value` / `None`) instead of the
  recordset, and re-browses it when the empty-`view_type` fallback needs `view.type`. A default
  view returns `null` where Python has `False` (both falsy).
- `NameManager` instances are `Arc<Mutex<..>>` handles (Python: shared mutable objects with a
  parent/children object graph); the sibling units mutate through the same accessors. The nodes
  it stores are `NodeRef` snapshots (tag, attributes, serialized XML) instead of lxml handles —
  the node handles are not `Send`. `_raise_view_error` / `_log_view_warning` receive the node as
  its serialized XML (Python passes the element and reads `node.sourceline`, which has no
  equivalent in `sxd-document`).
- `_date_name = 'date'` is a module constant (`DATE_NAME`) because the port has no per-model class
  attributes; addons overriding `_date_name` will need a registration point (integrator).
- `field.groups` as a method/closure (`GroupsSpec::Method` name/closure) cannot be resolved to a
  csv string by `_get_field_groups`; it is treated as no restriction with a warning (Python fields
  always carry the csv string there).
- `models[self._name].union(...)` in `_get_view_fields` for `graph`/`pivot` is a no-op in the
  Python source (`set.union` result is not assigned); the port keeps the no-op (including the
  `KeyError` when the entry is missing) and documents it.
- `must_exist_actions`: the port refuses `browse(0)` (its `browse` panics on the falsy id, which
  the Python int path does not), so id 0 browses an empty recordset — same outcome
  (`exists()` empty → the "does not exist" error).
- `issubclass(view.pool[model], view.pool['ir.actions.actions'])` is evaluated by walking the
  `_inherit` chains (the port's registry classes keep no MRO).
- `_get_view_cache` flags: the ormcache key expression
  `"_get_view_cache_key(view_id, view_type, **options)"` is stored verbatim in
  `MethodFlags.ormcache`; the ormcache dispatcher (unit orm-core) must evaluate it against `self`
  like `orm/cache.py::determine_key` does.
- The unit tests run on a std-only `block_on` (entry file) because the generated unit crate has
  no tokio dev-dependency; in the real crate they can be switched to `#[tokio::test]`.

## Dependencies added
- (none — only `odoo`, `odoo-orm`, `odoo-tools` and the already-listed `serde_json`/`chrono` are
  used; `indexmap` is deliberately not imported, the `{model: [fields]}` dicts are `Object`s)

## For the integrator
- `models.rs` aggregator: nothing to change (`defs()` lists the single `Base` extension).
- **`res.groups._get_group_definitions` (unit base-access) must return `Ret::Value` carrying the
  definitions *data dict*** (`{group_id: {"refs": [...], "supersets": [...], "disjoints": [...]}}`),
  because `NameManager::fetch_group_definitions` builds `odoo_tools::set_expression::
  SetDefinitions` from it — a `SetDefinitions` object cannot travel through the dynamic `call` API.
- The arch convention (see Deviations) is binding for the sibling view units:
  - `ir.ui.view._get_combined_arch` (unit base-ir-ui-view-2) must return the combined arch as a
    string value;
  - `ir.ui.view.postprocess_and_fields` (unit base-ir-ui-view) must take `arch` (string) +
    `model` (kw) and return `(arch, models)` as a two-element value, `models` being
    `{model: [field names]}`;
  - `ir.ui.view._postprocess_access_rights` / `_postprocess_debug` (unit base-ir-ui-view) must
    take the arch as a string and return the transformed string;
  - `ir.ui.view._raise_view_error(message, node_xml)` / `_log_view_warning(message, node_xml)`
    (unit base-ir-ui-view) receive the node as serialized XML (no source line available);
  - `_validate_view` / `_postprocess_view` (unit base-ir-ui-view-2) must pass the two group
    expressions to `NameManager` through `name_manager::NodeInfo { model_groups, view_groups }`
    and build `NodeRef` snapshots for the nodes they hand to `has_field` / `must_have_*`
    / `must_exist_*`; `_add_missing_fields` uses
    `field_entry_set_default_info` / `field_entry_append_groups` / `field_info`.
- `_get_view_cache` is registered with `.ormcache("templates", &["_get_view_cache_key(view_id,
  view_type, **options)"])`: the ormcache dispatcher must evaluate that expression against `self`
  (the `tools.conditional` dev_mode gate is dropped).
- The unit crate lacks a tokio dev-dependency, so the tests use a std `block_on` (entry file,
  `#[cfg(test)]`); the integrator may switch them to `#[tokio::test]` once the crate compiles as
  a whole.
- `default_view` (unit base-ir-ui-view) is called dynamically; its return is read as a view id
  (`Value` int / `False` / `null`, or a one-record recordset).
