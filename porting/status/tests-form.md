# tests-form
- Crate: odoo-tests (`crates/core/odoo-tests`)
- Source: `odoo/tests/form.py`
- Status: complete (the call sites that need ORM methods not in the shim are `todo!()`/`call`-by-name — see "Not ported" and "For the integrator")

## Ported
- `form.rs`: `Form` (`__init__` as `new(record, view)`, `from_action`,
  `_process_view` + `_get_one2many_edition_view` over
  `odoo_tools::xml_utils` trees, `__str__` as `Display`,
  `_init_from_record`/`_init_from_defaults`, the attribute protocol
  `__getattr__`/`__getitem__` -> `get`, `__setattr__`/`__setitem__` ->
  `set`/`set_in`, `_get_modifier` -> `get_modifier`/`get_modifier_in`,
  `_get_context`, `_get_eval_context`, `_get_all_values`, `_get_values`
  -> `get_values_in`, `_get_save_values`, `_perform_onchange`,
  `_get_onchange_values`, `_apply_onchange` + `_apply_onchange_`,
  `save`, `record`, `__exit__` -> `exit`/`exit_in`); `O2MForm`
  (form.py:648) folded into the same `Form` type behind its `o2m`
  context, built by `Form::o2m_form` — its overrides
  (`_get_modifier`, `_get_eval_context`, `_get_onchange_values`,
  `save`, `_get_save_values`) are the `*_in(parents)` variants;
  `X2MProxy`/`O2MProxy`/`M2MProxy` (ids, len, `_model`, `_records`,
  `new`->`new_form`, `edit`, `remove`, `get`, `iter`, `contains`,
  `add`, `set`, `clear`, `_assert_editable`);
  `convert_read_to_form`, `_cleanup_from_default`, `get_static_context`
  (+ the `ast.literal_eval` equivalent over the safe_eval AST),
  `MODIFIER_ALIASES` -> `modifier_alias`; the view data types
  `ViewInfo`/`FieldViewInfo`/`O2MSelfContext`/`ViewArg`/`SetValue`/
  `AttrValue`.
- `form/x2m.rs`: `UpdateDict` (changed tracking, `changed_items`,
  `update`, `clear`, `__repr__` as `Display`), `UpdateValue` (the
  stand-in for "any dict entry"), `X2MKey` (int / `NewId` /
  `virtual_<n>` keys), `X2MValue` (`__getitem__` with negative
  indices, `__contains__`, `__iter__`, `__len__`, `__eq__`,
  `get_vals`, `add`, `remove`, `clear`, `create` with the global
  `virtual_` counter, `update`, `to_list_of_vals`),
  `O2MValue.to_commands(convert_values)`, `M2MValue.to_commands()`
  (LINK/UPDATE/CREATE/DELETE vs UNLINK, changed-only payloads,
  nested x2many converted recursively) — `#[test]`s for all of it.
- `form/dotter.rs`: `Dotter` (`__getattr__` -> `get_attr`, nested
  dicts wrapped, x2many/scalars passed through) — `#[test]`s.

## Not ported (todo!() in code)
- `form.rs` `get_view_refs` (form.py:297) — Python calls
  `ir.ui.view._get_view_refs(node)` with the lxml node itself; the
  port's calling convention carries only `Value`s, so the call is a
  `todo!()` until the ORM settles an XML-node argument convention
  (unit orm-access). The code after it (default-subview fetch,
  `_models_info` merge) is written and runs once the call is wired.

## Dropped (no Rust equivalent needed)
- `Form.__enter__` — the context-manager entry returns the form itself;
  the port builds the form and calls `exit(has_error)` /
  `exit_in(owner, parents, has_error)` at scope end.
- `X2MValue.__repr__`/`UpdateDict.__repr__` as exact Python strings —
  ported as `Display` with the same shape (changed keys marked `*`),
  not byte-identical reprs.
- `Form.__getattr__`/`__setattr__` dunder dispatch — Rust has no
  dynamic attributes; the explicit `get`/`set`/`recs`/`m2m` API replaces
  them (documented in the module header).

## Deviations from the Python behaviour
- Attribute access is explicit: `form.partner_id` -> `form.get("partner_id")`
  (returning an `AttrValue`: plain `Value`, browsed many2one `Records`,
  `O2MProxy` or `M2MProxy`), `form.name = 'x'` -> `form.set("name", "x")`,
  proxies via `form.recs("line_ids")` / `form.m2m("group_ids")`.
- `O2MForm` is not a subclass: it is a `Form` with an `o2m` context. The
  overrides need the owner form, which Rust cannot store in the object
  (Python keeps `self._proxy._form`), so every sub-form method takes the
  chain of enclosing forms `parents: &[&Form]` (immediate parent last):
  `set_in`, `save_in(owner, owner_parents)`, `get_modifier_in`,
  `exit_in`, `proxy.new_form(owner, owner_parents)`,
  `proxy.edit(...)`, `proxy.remove(owner, owner_parents, ...)` etc.
  The plain/sub variants refuse the wrong shape with an internal error
  before doing anything.
- `self._view['tree']` (the live lxml tree) is stored as the serialized
  `arch` string and re-parsed on demand (`ViewInfo::parse_tree`); the
  o2m sub-views `_get_one2many_edition_view` grafts into the tree are
  kept alive in `ViewInfo::keep_alive` (their arenas hold the grafted
  nodes).
- `X2MValue`/`UpdateDict`/`Dotter` values passed to `safe_eval`
  (modifier expressions, field contexts, `Dotter(parent._values)`)
  render as plain `Value`s: an x2many becomes its id list (the
  `list(value)` of mode `'all'` — same truthiness/len), a nested dict
  becomes a `Value::Object` (dict attribute access == `Dotter`).
- The `M2MProxy`/`O2MProxy` handles store the field name + a copy of
  `_field_info` instead of aliasing `form._values[...]`; the value is
  read through the owner form passed to each method.
- `daterange_field_names` keys: Python would key the map with the raw
  option value (possibly `None` or a non-string) and build an entry
  nothing can read; the port keeps string keys and skips unusable ones.
- `'relation_field' in field_info` (form.py:685) only threads the chain
  when the value is a string; Python would use `None` as a key.
- `UpdateDict` values are the `UpdateValue` enum (value / x2many / nested
  dict) instead of arbitrary Python objects; `form.get` returns
  `AttrValue` accordingly. A `Records` assigned to a non-relational
  field is refused (Python would store the recordset object in the dict).
- `to_commands` returns `Vec<Value>` command *tuples* `(code, id,
  values)` (Python builds raw tuples); `Command::code()` gives the
  integer codes.
- `remove()` on the maps uses `shift_remove` (Python dict `del` keeps
  order; `swap_remove` would not).
- Tests hand-build `ViewInfo`s because `Form::new` needs
  `get_views`/`web_read`/`onchange` (see below); `build_view` mirrors
  the `_process_view` invariant that every view field has a modifiers
  entry.

## Dependencies added
- none (only crates already in `crates/core/odoo-tests/Cargo.toml`:
  odoo, odoo-tools, odoo-orm, indexmap, chrono, log, tokio, sxd-xpath,
  sxd-document transitively via odoo-tools).

## For the integrator
- `Records::call` / `get` / `set` / `flush_all` / `transaction().clear()`
  in the odoo-orm shim are `todo!()` stubs — this unit calls them by
  signature (`get_views`, `web_read`, `web_save`, `onchange`,
  `_onchange_spec`, `_get_view_refs`); nothing to change in this file
  once the ORM units land, except `get_view_refs` (form.py:297), whose
  lxml-node argument needs an ORM-side convention — see "Not ported".
- The `Form` API surface (method names, the `parents` chain parameter,
  `AttrValue`/`SetValue` enums) is the contract the addon tests will be
  written against; if the integrator renames anything, update the
  module header table in `form.rs` too.
- Submodule files: `form.rs` declares `form/x2m.rs` and
  `form/dotter.rs` via explicit `#[path]` attributes (required: the
  unit scratch crate loads `form.rs` through `#[path]` and resolves
  child modules relative to its own `src/` without them).

## Integration pass (tests-integration)
- Nothing to rewire in this unit: the crate compiles and tests green with
  the form seams unchanged. `Records::call` / `get` / `set` / `flush_all`
  are real in odoo-orm now, so the by-signature call sites run once an
  addon exercises them; the only remaining gap is `get_view_refs`
  (form.py:297), whose `ir.ui.view._get_view_refs(node)` lxml-node
  argument still needs an ORM-side convention (see "Not ported").
