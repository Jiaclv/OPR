# orm-search
- Crate: odoo-orm (files `src/models_search.rs` + `src/models_search/field_sql.rs`,
  `src/models_read_group.rs`, `src/models_company.rs`)
- Source: `orm/models.py` (lines 118-129, 152-196, 1416-1497, 1521-1622, 1677-2377,
  2380-2393, 3341-3441, 4734-4953, 5048-5125, 5243-5282) plus the field-SQL parts of
  `orm/fields.py` (1357-1651), `orm/fields_temporal.py` (82-116) and the `join`
  dispatch of `orm/fields_relational.py` that the landed units left to this one
- Status: partial — every symbol of the task is ported; the remaining `todo!()`s are
  calls into other units' machinery (orm-read fetch internals, orm-crud
  get_property_definition, base-addon ir.access/ir.default/res.currency,
  odoo_tools::get_lang) and two contract gaps (see below)

## Ported
- models_search.rs: `search_count`, `search`, `search_fetch`, `_search_display_name`,
  `name_search`, `_field_to_sql`, `_check_qorder` (regex_order, part-by-part like
  models_recordset.rs), `_order_to_sql`, `_order_field_to_sql` (m2o delegation through
  the comodel order, `__m2o_order_seen` bookkeeping, COALESCE for booleans,
  `array_position` for selections), `_search` (active_test auto-condition, the landed
  `Records::access_domain`/`check_access` for the security domain, the
  `('id','any!',query)` browse-and-filter optimization, order and limit/offset),
  `_as_query`, `exists`, `lock_for_update`, `try_lock_for_update`,
  `search_read`, and the registered `base_methods()` (decorators per the Python:
  `search*`/`name_search`/`search_read` `@model @readonly`, `search_fetch`
  `@model @private @readonly`, `exists`/`lock_for_update`/`try_lock_for_update`
  `@private`, `_search`/`_search_display_name` `@model`)
- models_search/field_sql.rs (pub free functions for the integrator — see below):
  `Field.to_sql` (fields.py:1357, per-type dispatch incl. the related traversal
  `_compute_sql_related`, the compute_sudo/sudo table rebinding), 
  `Field.property_to_sql` (fields.py:1411 + `fields_temporal.py` date/datetime
  granularities with the `tz` context and `date_trunc`/`date_part`), 
  `Field.condition_to_sql` (fields.py:1419 + `_condition_to_sql` `:1432` with the
  in/not-in null rewrites, the like family with unaccent, inequalities with
  `falsy_value`, `any!` over a Query/SQL, the Boolean override of fields_misc.py:36,
  `_condition_to_sql_company`), `Field.filter_function` (fields.py:1570: `in`,
  the like regex builder, inequalities) + `Field.expression_getter` (with the
  `id.origin` override), `Field.join` dispatch (m2o/o2m/m2m),
  `field_join_only_ids` for the m2m groupby, `falsy_value` per type
- models_search.rs, bottom: `_operator_child_of_domain` /
  `_operator_parent_of_domain` (domains.py:1874/1900, as `child_of_domain` /
  `parent_of_domain` returning `HierarchyResult::{Domain, Ids}`) — they run `search`
  and `mapped`, so they live here; the integrator wires
  `domains/optimize.rs::_operator_hierarchy` to them
- models_read_group.rs: `parse_read_group_spec`, `READ_GROUP_AGGREGATE` (as
  `read_group_aggregate`), `_read_grouping_sets` (the m2m decomposition with all
  combinations of m2m specs, GROUPING SETS SQL, the GROUPING() bitmask dispatch,
  column post-processing), `read_group` (the recordset→id decoders are dropped —
  see Dropped), `_read_group`, `_read_group_select` (incl. `sum_currency` gate and
  the `recordset` gate), `_read_group_groupby` (properties/m2o-path/m2m/date
  granularity/boolean branches), `_read_group_having` (the polish-notation stack),
  `_read_group_orderby` (aggregate terms, m2o delegation, selection
  `array_position`, day_of_week), `_read_group_empty_value`,
  `_read_group_postprocess_groupby`, `_read_group_postprocess_aggregate`,
  `_read_group_expand_full`, `might_duplicate_rows`; registered `base_methods()`
  (`read_group`/`_read_group`/`_read_group_empty_value`/`_read_group_expand_full`
  `@model`)
- models_company.rs: `to_record_ids`, `check_company_domain_parent_of`,
  `check_companies_domain_parent_of` (module-level, as free async functions taking
  the model), `_check_company_domain` (+ the `unquote` form as
  `check_company_domain_unquoted`), `_check_company` (regular/property fields, the
  res.company/company_id/company_ids resolution, filtered_domain comparison, the
  three `_lt` message templates through `ir.model.fields._get`), registered
  `base_methods()` (`_check_company_domain`, `_check_company`, no decorators, as in
  Python)

## Not ported (todo!() in code)
- models_search.rs `search_fetch` — models.py:1482/1485 use
  `Records::_determine_fields_to_fetch` and `Records::_fetch_query` (unit orm-read);
  the flow up to the query and the empty-query shortcut is ported
- models_search.rs `_search` — the non-superuser security domain now calls the
  landed `Records::access_domain` / `check_access`; it still bottoms out in
  models_access.rs's own todo (`ir.access._get_all_access`, base addon)
- models_search.rs `search_read` — calls `fields_get` (unit orm-read) and
  `_read_format` (unit orm-read) through `call`
- models_search.rs `_order_field_to_sql` / models_read_group.rs
  `_read_group_orderby` — the `Query._order_groupby` bookkeeping (models.py:4821,
  4830, 4833, 4858, 2260-2262) waits on public accessors of `query.rs` (see For the
  integrator)
- models_search/field_sql.rs `field_to_sql` — the company-dependent branch
  (fields.py:1378) needs `ir.default._search` producing an SQL subselect and
  `get_company_dependent_fallback` (units base-res-config/orm-crud); the stored
  column path and the related traversal are ported
- models_search/field_sql.rs `property_to_sql` — the Properties branch
  (fields_properties.py:686) needs `get_property_definition` (unit orm-crud); the
  `week` granularity (fields_temporal.py:102) needs `get_lang(env).week_start`
  (unit orm-read/tools-a)
- models_read_group.rs `_read_group_select` — `sum_currency` needs
  `res.currency._current_rate_sql` (unit base-res-currency) which returns an SQL
  object that cannot travel through `call`
- models_read_group.rs `_read_group_groupby` — the Properties branch
  (models.py:2138) needs `get_property_definition` (unit orm-crud)
- models_read_group.rs `_read_group_orderby` — the `day_of_week` branch needs
  `get_lang(self.env).week_start` (models.py:2284, unit orm-read)
- models_read_group.rs `_read_group_expand_full` registered form — the `groups`
  recordset argument cannot travel through `call` (contract §13); the inherent
  method is implemented
- The per-type `to_sql`/`join`/`condition_to_sql` of the relational fields
  (`fields_relational/sql.rs`, unit orm-fields-2) still carry their own `todo!()`s
  (`base_to_sql`, `base_condition_to_sql`, `comodel_search`, the m2o join
  restriction, `many2many_join`) — they resolve once the integrator wires them to
  this unit's functions (below)

## Dropped (no Rust equivalent needed)
- `read_group`'s recordset→id decoders (models.py:1975-1992) — the port's
  `_read_group` already returns ids for the relational values (a recordset cannot
  travel in a `Value`, contract §13)
- `_read_group_expand_full`/`read_group` `@typing.final` — no Rust equivalent
- the `to_flush` metadata of `SQL.identifier(..., to_flush=self)` in `Field.to_sql`
  — the port's `SQL` carries no flush metadata (like odoo-tools' SQL)
- `_read_group`'s `assert next(column_iterator, None) is None` — the port slices the
  transposed columns by index instead of iterating

## Deviations from the Python behaviour
- Relational groupby/aggregates values are ids (`False` for empty) instead of
  recordsets (contract §13); `read_group`'s output is unchanged (it decoded
  recordsets to ids anyway)
- `_search_display_name` reads only `_rec_name`: `_rec_names_search` is not carried
  by `ModelMeta`/`ModelClass` yet (contract gap — the integrator adds the attribute
  and plugs it into the `search_fnames` computation of `_search_display_name`)
- `_order_field_to_sql`'s `__m2o_order_seen` frozenset of field objects is a list of
  `"model.field"` strings in the context, like `models_recordset.rs` does for its
  sort (`__m2o_order_seen_sorted`)
- The `('id','any!',query)` branch of `_search` calls `get_result_ids()` on the
  query (Python requires the memoized `_ids` and skips the branch otherwise; the
  SQL fallback computes the same set, so results are identical, at the cost of one
  executed query instead of a subselect). `env._add_to_access_cache` is skipped (a
  warm-up of the read-access cache, which models_access.rs owns through private
  helpers; skipping only misses the cache, never a permission)
- `check_company_domain` takes `companies` as ids (`Value`); the `unquote` form is a
  separate function (`check_company_domain_unquoted`) because a plain string is
  indistinguishable from an expression in a `Value`. `check_company` converts the
  companies recordset to its ids before calling `_check_company_domain` (what
  `to_record_ids` does inside Python's version anyway)
- `_check_qorder`/`_order_to_sql` validate the order string part by part (the port
  regex matches one part, like `models_recordset.rs`); Python's whole-string regex
  with the `(?<!,)` guard is equivalent up to the empty-part rejection
- `_as_query` refuses recordsets holding new ids with an internal error (Python
  would embed the `NewId` object into the SQL and fail at mogrify time)
- `Field.to_sql` skips `check_field_access` in superuser mode (a no-op there in
  Python) and calls it through the method chain otherwise
- `filter_function`'s `in`-with-falsy branch tests `False in value` with Python's
  loose equality (`py_eq`), and the like predicate uses `misc.remove_accents` for
  `registry.unaccent_python`
- `parse_read_group_spec`/order regexes use `$` without Python's trailing-`\n`
  tolerance (same as orm-domain's regexes)

## Dependencies added
- none (all crates used are already in the unit crate's list)

## For the integrator
- Add public accessors to `query.rs` (unit orm-domain) for the private
  `order_groupby` field of `QueryState` — `push_order_groupby(SQL)`,
  `order_groupby() -> Vec<SQL>`, `clear_order_groupby()` — then replace the
  `push_order_groupby(table, sql)?` calls of `models_search.rs::_order_field_to_sql`
  (models.py:4821/4830/4833/4858) and the read-order-groupby block of
  `models_read_group.rs::_read_group_orderby` (models.py:2260-2262) with them
- `query.rs:747` `TableSQL::get` todo ← `models_search::field_to_sql` (wrap in
  `FieldSQL::new(table, field, expr)`)
- `query.rs:787` `TableSQL::join_field` todo ← `models_search::field_join`
- `query.rs:848` `FieldSQL::property` todo ← `models_search::property_to_sql`
  (async in the port: `many2one_property_to_sql` joins; make `FieldSQL::property`
  async or route through `models_search`)
- `domains/condition.rs:253` todo (`orm/domains.py:1064 needs Records._search`) ←
  `Records::_search` (models_search.rs) or `models_search::field_sql` helpers
- `domains/condition.rs:389` todo (`orm/domains.py:1146`) ← `Records::_as_query`
  (models_search.rs) + `Records::_filtered_access` (unit orm-access)
- `domains/condition.rs:435` todo (`FieldDef::filter_function`) ←
  `models_search::field_sql::filter_function`
- `domains/condition.rs:471` todo (`FieldDef::condition_to_sql`) ←
  `models_search::field_sql::condition_to_sql` (+ `Records::check_field_access`,
  unit orm-access)
- `domains/optimize.rs:526` todo (`Records.sudo()._search`) ← `Records::_search`
- `domains/optimize.rs:843/856/867` todos (the hierarchy walk) ←
  `models_search::child_of_domain` / `models_search::parent_of_domain` /
  `models_search::HierarchyResult`
- `domains/optimize.rs:1026` todo (`Records.browse(ids)._as_query`) ←
  `Records::_as_query`
- `domains.rs:113` todo (the Custom predicate fallback) ← `Records::_as_query`
  (with `Records::_filtered_access`, unit orm-access)
- `fields_relational/sql.rs:25` `base_to_sql` todo ←
  `models_search::field_sql::field_to_sql`
- `fields_relational/sql.rs:29` `base_condition_to_sql` todo ←
  `models_search::field_sql::base_condition_to_sql`
- `fields_relational/sql.rs:36` `comodel_search` todo ← `Records::_search`
  (models_search.rs)
- `fields_relational/sql.rs:221` (m2o join restriction) and `:454`
  (`many2many_join`) todos ← `Records::_search`
- `_rec_names_search`: extend `ModelMeta`/`ModelClass` (unit orm-core) with the
  attribute and plug it into `models_search.rs::_search_display_name`
- `u.cmd orm-search check` — the generated `porting/tmp/units/orm-search/src/lib.rs`
  predates the extension of `models.rs::base_model_methods()` to the second-wave
  modules; the missing `#[path]` module declarations (`model_classes`,
  `registry_setup`, `registry_init`, `models_write`, `models_create`, `models_copy`,
  `models_schema`, `models_read`, `models_defaults`, `models_display_name`,
  `models_translations`, `models_fields_access`, `models_access`, `models_onchange`,
  `models_import_export`) were added to this unit's scratch `lib.rs` (a generated,
  not-committed file) so that `models.rs` compiles — regenerate it as usual

## Verification
- `u.cmd orm-search check`: clean — zero errors, zero warnings (whole unit crate).
- `u.cmd orm-search test`: 455+ passed; every test of this unit's three files passes;
  the only failures are in other units' in-progress files (`model_classes.rs`,
  `registry_setup.rs`, `models_import_export.rs` — mid-work by units orm-registry /
  orm-access at the time of writing), and they keep shrinking as those units land.
  `#[ignore]`d: `test_exists_and_locks` and `test_read_group_end_to_end` (need
  PostgreSQL), `test_check_company_inconsistency_error` (needs PostgreSQL and the
  base addon's `ir.model.fields` / `display_name`). Several `#[should_panic]` tests
  pin the exact `todo!()` messages of the not-yet-wired call sites (query.rs field
  SQL, `Query._order_groupby`, the m2m comodel search, the week granularity); they
  must be updated (or un-pinned) when the integrator wires those calls.
