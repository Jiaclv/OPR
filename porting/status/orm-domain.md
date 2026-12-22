# orm-domain
- Crate: odoo-orm (files `src/identifiers.rs`, `src/types.rs`, `src/utils.rs`, `src/commands.rs`,
  `src/domains.rs` + `src/domains/*`, `src/query.rs`)
- Source: `orm/identifiers.py`, `orm/types.py`, `orm/utils.py`, `orm/commands.py`,
  `orm/domains.py`, `orm/query.py`
- Status: partial — all six Python files are ported. Steps 1–3 done and integrated:
  the AST, the normalisation/optimisation pipeline and the query builder run against
  the real `FieldDef` / `Records` of orm-core, and all orm-domain tests pass on the
  integrated crate. The remaining `todo!()`s are calls into the not-yet-ported
  search/access machinery of units orm-search / orm-access / orm-crud (each
  attributed at the call site).

## Ported
- identifiers.rs: `NewId` (uuid identity; constructors, `origin`/`ref_`/`is_new`/
  `is_truthy` (`__bool__`), `py_str` (`__str__`), `Display` (`__repr__`), Eq/Hash by
  uuid, `Ord` = Python's mixed int/NewId order `1, NewId(1), 2, NewId(2), NewId()`),
  `Id { Db(i64), New(NewId) }` + `Default` (the falsy `Db(0)` placeholder, needed by
  `unwrap_or_default()` on id collections — environments.rs uses it), the reserved
  `__new_id__` `Value` convention, `IdType`
- types.rs: `DomainType`, `ContextType`, `ValuesType`, `CommandValue`
- commands.rs: re-export of `odoo::value::Command` (codes 0-6) and the builders
  `create`/`update`/`delete`/`unlink`/`link`/`clear`/`set` with docstrings
- utils.rs: the 4 regexes, `is_collection`, `SUPERUSER_ID`, the `_read_group`
  granularity tables (`RelativeDelta`), `SQL_OPERATORS` (`SQL` objects),
  `check_object_name`, `check_pg_name`, `parse_field_expr`, `expand_ids`, `PrefetchId`,
  `PrefetchField`, `PrefetchRelational`, `OriginIds`, `PrefetchUnion`, `Reversed`,
  `Prefetch` (+ `relational`/`origin`/`union`), `ReversibleComparator`
- query.rs: `_sql_from_table`, `_generate_table_alias`, `Query` (joins with the
  LEFT-JOIN-kind upgrade rules, where, select/subselect, `set_result_ids` ordered via
  `unnest WITH ORDINALITY`, async `get_result_ids`/`len` running
  `env.execute_query`), `TableSQL` (field lookup against `ModelClass::field`;
  unknown fields give the plain qualified identifier), `FieldSQL`
- domains.rs (+ `domains/operators.rs`, `domains/value.rs`, `domains/domain.rs`,
  `domains/condition.rs`, `domains/optimize.rs`, `domains/temporal.rs`):
  - the `Domain` AST as one enum (Bool/Not/Nary/Custom/Condition) with `__new__`'s
    full normalization (prefix-notation stack parsing, `internal=True`, TRUE/FALSE
    leaves), `TRUE`/`FALSE`/`custom`/`AND`/`OR`, `&`/`|`/`~` (+ the append shortcut
    and bool absorption), `is_true`/`is_false`/`is_condition`, `iter_conditions`/
    `map_conditions`, the legacy polish-notation list (`__iter__`/`__repr__`),
    `_negate` with the inequality `IS NULL` rewrite via `field.falsy_value`,
    `_to_sql` for Bool/Not/Nary, `validate`
  - the async optimization pipeline: `optimize`/`optimize_dynamic`/`optimize_full`
    (search_domain threaded through the context in legacy-list form)/`_optimize`
    fixed-point with per-node `_opt_level`/`_optimize_step`
  - `DomainCondition`: `__get_field`/`_field` (`ModelClass::field` +
    `parse_field_expr`), `checked()`, the FULL-level steps (path decomposition into
    `any`, inherited-field resolution, the `search`-method branch with the boolean
    tautology, the not-stored raise), `_optimize_field_search_method` (su/compute_sudo
    handling, the any-branch comodel setup with `field.context`/
    `bypass_search_access`, the `determine_domain` fallbacks: direct, inversed
    operator, `any!`-compat with the warning, `'='`/`'!='` per-value OR/AND, the
    final `Unsupported operator` UserError), `is_condition`, the operator/field-type
    dispatch tables (`_OPTIMIZATIONS_FOR`, `_MERGE_OPTIMIZATIONS` — the decorator
    registrations), `_optimize_nary_sort_key`, the nary `_optimize_step` (children,
    flatten, sort, merge until shrink, skip-if-unchanged)
  - the optimizations: `_operator_equal_if_value`, `_operator_equal_as_in`,
    `_optimize_in_set`, `_optimize_in_required` (real: `field.falsy_value` map +
    `registry.not_null_fields`), `_optimize_any_domain`, `_optimize_any_domain_at_level`
    (comodel resolution, x2m context, the `search_domain` propagation with the
    restricted-domain custom SQL closure — the `_search` inside stays with orm-search),
    `_optimize_like_str` (relational/non-relational falsy branches),
    `_optimize_relational_name_search`, `_optimize_boolean_in`, `_optimize_boolean_in_all`,
    `_optimize_type_selection` (static selections, the `not any (False)` gate),
    `_optimize_any_with_rights` (env.su / bypass_search_access),
    `_optimize_m2o_bypass_comodel_id_lookup`, `_merge_set_conditions` +
    `intersection`/`union`, the mono-value/x2many/any/not-any merges with their
    field-type gates, `_optimize_same_conditions`
  - the temporal conversions `_value_to_date`/`_value_to_datetime` with
    `parse_date(value, now, week_start)` (now = `env.cr.now()`, tz = `env.tz()`,
    naive-UTC → local shift for datetimes) including `parse_date`'s ISO head
    (`\d+-`-prefixed strings go to `parse_iso_date` before any environment access),
    the iso_only format-check keeping the raw string, and `_optimize_type_date` /
    `_optimize_type_datetime` (inequality shifting with microsecond truncation and
    overflow branches, in→range AND/OR with `not in` inversion) and the `_relative`
    dynamic-level variants
  - `_as_predicate` for Bool/Not/Nary/Custom(filtered) and the Condition prelude
    (empty records, DYNAMIC_VALUES re-optimize, child_of/parent_of → FULL, Query
    values → `get_result_ids` 'in' sets, `display_name.no_error` / `id.origin`)

## Not ported (todo!() in code) — all attributed to later units
- unit orm-search: `Records._search` (condition.rs any-branch, the
  search_domain-restricted custom SQL, `_optimize_x2m_in_operator`),
  `Records.search` + the parent/child walk (`_operator_hierarchy`,
  `_operator_child_of_domain`, `_operator_parent_of_domain`),
  `Records.browse(ids)._as_query` (x2m-in and the Custom predicate fallback and
  `_as_predicate`'s SQL-value branch), `FieldDef::to_sql` / `property_to_sql` /
  `join` / `condition_to_sql` / `filter_function` (fields.py:1416/1687 — declared in
  fields.rs by orm-fields, implemented per type by orm-fields-1/orm-search)
- unit orm-access: `Records.check_field_access` (`_optimize_field_search_method`,
  condition `_to_sql`), `Records.sudo(False)._access_domain`
  (`_operator_access_rule_domain`), `Records._filtered_access` (the Custom predicate
  fallback and `_as_predicate`'s SQL-value branch)
- unit orm-crud: `Records.get_property_definition` (`_optimize_properties_date_datetime`)
- unit orm-records (with orm-search): `mapped('parent_path')`/`mapped(parent)`/`filtered`
  in the hierarchy walk
- unit tools-a + orm (lang): `parse_date`'s `week_start` comes from the lang record;
  the port passes Monday (0) — see Deviations

## Dropped (no Rust equivalent needed)
- types.py `ModelType` TypeVar; the module's re-exports; `IdType`'s `str` arm
- utils.py `Prefetch.__AlwaysHash`; the `Reversible`/`Collection` ABC machinery
- domains.py `__add__`/`__radd__` list back-compat (use `&` / `iter_legacy`);
  `__hash__` raising (no Hash impl); `Domain.__eq__` raising (the subclasses compare)
- query.py `__copy__` (the port's `clone()` shares the state handle); DeprecationWarnings
  (the port takes `SQL` only); `__bool__`/`__iter__`/`__len__` dunders folded into
  `is_empty`/`iter_legacy`/async `len`
- domains.py `_field_instance` cache on conditions — re-resolved per use
- tz-aware datetimes in `_value_to_datetime` — `Value::Datetime` is always naive

## Deviations from the Python behaviour
- `NewId` equality/hash is uuid identity (Python compares origin/ref payloads); bare-
  `NewId` sort ties break on the uuid; `__repr__`'s fallback prints the uuid hex; a
  `NewId` inside a `Value` is truthy (test ids through `Id::is_truthy`)
- `OriginIds` skips a real id `0` where Python crashes (`0.origin`)
- `expand_ids` collects its source eagerly
- `ReversibleComparator::lt` treats incomparable values as "not less" where Python
  raises TypeError
- `parse_field_expr` returns `Option` where Python raises ValueError (unit contract)
- `CondValue::Set` covers both Python `set` and `OrderedSet`; the set keeps a `Vec`
  with `py_eq` membership (`Value` cannot be `Hash`)
- `Value::Null` conditions normalize to `False` in `checked()`; the legacy list of a
  condition whose value is a Query/SQL renders their repr strings
- `_optimize`'s unchanged-children check compares structurally where Python compares
  object identity (equivalent: the merges are deterministic)
- `_optimize_field_search_method`: Python distinguishes `NotImplementedError` (no
  search method) from `UserError` (the search raised); the port treats any
  determine-domain error the same way (kept as `original_error`), and the final
  `Unsupported operator` UserError uses the composed class description instead of the
  `ir.model` display name (that would need an ORM lookup) and is not translated
- `field.compute_sql` is approximated by `field.related.is_some()` — the explicit
  `compute_sql=` parameter is not part of `FieldDef` yet (contract gap for orm-fields)
- `parse_date(value, now, week_start=Monday)` — Python takes the week start from the
  env's lang (`get_lang(env).week_start`); the port passes Monday (0). The port
  mirrors `parse_date`'s head: `\d+-`-prefixed strings go to `parse_iso_date` before
  any environment access, so ISO conditions never need a cursor
- `_optimize_type_selection` skips fields whose `selection` is a method (Python would
  iterate the raw string — nonsensical; the port leaves the condition unchanged)
- Regex `$` accepts a trailing `\n` in Python but not in Rust

## Dependencies added
- none (uuid, regex, once_cell, indexmap, chrono, chrono-tz, futures are already in
  the crate's list)

## For the integrator
- Lead fix (2026-12-22, reported by unit account-mdl-account_account_tag): `NaryDomain::optimize_step` (domain.rs) returned `self.clone()` — the *old* children — whenever the optimized children were structurally equal to the old ones, but `PartialEq` ignores `opt_level`, so after `optimize_full` an AND/OR node was leveled up over children left at a lower level and `to_sql` failed with "Must fully optimize" for every multi-leaf domain. The same identity mirror sat in `_optimize_any_domain_at_level` (the sub-domain of an `any` condition — the shape every dotted many2one path is decomposed into) and in the three `domain != self` checks of `DomainCondition::optimize_step`. Python compares by identity (`operator.is_`, `domain is value`) and mutates the objects in place; the port now uses `domain::is_same_object` (structurally equal *and* at the same level, sub-domains included) at those five places. Regression test `domains::domain::tests::optimize_full_levels_up_the_children_of_an_nary`.
- Every `todo!()` call above names its owning unit; when orm-search / orm-access /
  orm-crud land, replace the call sites in domains.rs, domains/* and query.rs
  (`FieldDef::to_sql` / `property_to_sql` / `join` / `condition_to_sql` /
  `filter_function` live in fields.py and are implemented per type in fields_*.rs
  by those units; `FieldDef::compute_sql=` parameter support is a contract gap to
  raise with orm-fields)
- `parse_date`'s week_start: wire `env`'s lang `week_start` when the lang record is
  reachable from the environment (tools-a / orm-read)
- `parse_field_expr`'s `Option` and the `Domain::from_value` error: callers in
  later units should map `None` to their own error type

## Verification (integration phase)
- `c.cmd test -p odoo-orm --no-fail-fast -- domains:: query::`: **61 passed, 0
  failed** (domain AST/parsing/algebra, operator tables, the condition optimizations
  with model-backed fixtures through `Registry::init` + `Environment::detached`,
  selection/required-field/x2many-gate/merge-gate coverage, temporal conversions and
  date/datetime optimizations, the query SQL generation, and the prefetch machinery)
- `c.cmd check -p odoo-orm --tests`: zero errors and zero warnings in my files
- `c.cmd test -p odoo-orm --no-fail-fast` (whole crate): 259 passed; the 17 remaining
  failures are all in other units' files (`cache.rs`, `environments.rs` /
  `environments/transaction.rs` — unit orm-core step 2; `fields_binary.rs`,
  `fields_properties.rs`, `fields_relational.rs` — unit orm-fields-1/2); none in
  orm-domain files
- doctests: 1 ignored — `method.rs - method::method (line 345)`, unit orm-core's
  `method!` macro doctest (`#[ignore]` was already in that file), not an orm-domain
  file
