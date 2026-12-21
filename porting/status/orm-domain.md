# orm-domain
- Crate: odoo-orm (files `src/identifiers.rs`, `src/types.rs`, `src/utils.rs`, `src/commands.rs`,
  `src/domains.rs` + `src/domains/*`, `src/query.rs`)
- Source: `orm/identifiers.py`, `orm/types.py`, `orm/utils.py`, `orm/commands.py`,
  `orm/domains.py`, `orm/query.py`
- Status: partial — all six Python files are ported; the parts that need the ORM
  field/recordset objects (`crate::fields::FieldDef`, `crate::records::Records` —
  unit orm-core) are `todo!()` at the field-access line, everything else is
  complete and tested.

## Ported
- identifiers.rs: `NewId` (uuid identity; constructors, `origin`/`ref_`/`is_new`/
  `is_truthy` (`__bool__`), `py_str` (`__str__`), `Display` (`__repr__`), Eq/Hash by
  uuid, `Ord` = Python's mixed int/NewId order `1, NewId(1), 2, NewId(2), NewId()`),
  `Id { Db(i64), New(NewId) }`, the reserved `__new_id__` `Value` convention
  (`NewId::to_value/from_value`, `Id::to_value/from_value`), `IdType`
- types.rs: `DomainType`, `ContextType`, `ValuesType`, `CommandValue`
- commands.rs: re-export of `odoo::value::Command` (codes 0-6, class docstring kept),
  the builders `create`/`update`/`delete`/`unlink`/`link`/`clear`/`set` with docstrings
- utils.rs: the 4 regexes, `is_collection` (COLLECTION_TYPES on a `Value`),
  `SUPERUSER_ID`, `READ_GROUP_TIME_GRANULARITY` / `READ_GROUP_NUMBER_GRANULARITY` /
  `READ_GROUP_ALL_TIME_GRANULARITY` (real `odoo_tools::date_utils::RelativeDelta`),
  `SQL_OPERATORS` (real `odoo_tools::sql::SQL`), `check_object_name`, `check_pg_name`,
  `parse_field_expr`, `expand_ids` (+`ExpandIds`), `PrefetchId`, `PrefetchField`,
  `RelationalCache`/`FieldCacheSnapshot`/`FieldCacheGetter`, `PrefetchRelational`,
  `OriginIds`, `PrefetchUnion`, `Reversed`, `Prefetch` (+ `relational`/`origin`/`union`),
  `ReversibleComparator` (hash now via `odoo_tools::misc::freehash`)
- query.rs: `_sql_from_table`, `_generate_table_alias`, `Query` (cheap `Arc<Mutex>`
  handle; `make_alias`, `add_join` with the LEFT-JOIN-kind upgrade rules,
  `add_where`, deprecated `join`/`left_join`, `order`/`groupby`/`having`/`limit`/
  `offset` accessors, `table`, `from_clause`, `where_clause`, `is_empty`, `select`,
  `subselect` (memoized-ids injection + `(SELECT 1 WHERE FALSE)`), async
  `get_result_ids`/`len` (todo on execution), `set_result_ids` (ordered via
  `unnest WITH ORDINALITY`), Display), `TableSQL` (an SQL identifier + model + query;
  `id`, `get`, `with_model`, `sudo`, `make_alias`, `join_field`), `FieldSQL`
  (expression + table, `property`), `ModelRef` placeholder for the recordset
- domains.rs (+ submodules `domains/operators.rs`, `domains/value.rs`,
  `domains/domain.rs`, `domains/condition.rs`, `domains/optimize.rs`,
  `domains/temporal.rs`): `Domain` AST as one enum (`Bool`/`Not`/`Nary(And|Or)`/
  `Custom`/`Condition`) with `__new__`'s full normalization (prefix-notation stack
  parsing, `internal=True` sub-domain processing, TRUE/FALSE leaves), `TRUE`/`FALSE`,
  `custom`, `AND`/`OR`, `&`/`|`/`~` (+ the AND-of-ANDs / OR-of-ORs append shortcut,
  bool absorption, condition operator inversion), `_negate` (INEQUALITY rewrite with
  the is-null branch behind a todo), `is_true`/`is_false`/`is_condition`,
  `iter_conditions`/`map_conditions`, the legacy polish-notation list
  (`__iter__`/`__repr__`), `validate`, `optimize`/`optimize_dynamic`/`optimize_full`
  /`_optimize` fixed-point driver with `_opt_level` per node, `_to_sql` for
  Bool/Not/Nary/Custom, `_as_predicate` dispatch (Bool/Not/Nary implemented; the
  predicates are `Arc<dyn Fn(&ModelRef) -> OdooResult<bool>>`); the operator tables
  (STANDARD/CONDITION/INTERNAL/NEGATIVE/_INVERSE_OPERATOR/_INVERSE_INEQUALITY —
  CONDITION_OPERATORS includes the decorator-registered `=`, `!=`, `=?`,
  `parent_of`, `child_of`, `access`), `OptimizationLevel`; `CondValue` (Value /
  OrderedSet / Domain / Query / SQL = Python's value classes) and the `Value`-based
  `OrderedSet` with set ops; the full registration tables (`_OPTIMIZATIONS_FOR`,
  `_MERGE_OPTIMIZATIONS`) with the `nary_condition_optimization` adapter ported
  block-by-block; the portable condition optimizations fully implemented and tested:
  `_operator_equal_if_value`, `_operator_equal_as_in`, `_optimize_in_set`,
  `_optimize_boolean_in`, `_optimize_boolean_in_all`, `_optimize_like_str` (str /
  SQL / TypeError branches; the falsy branch behind the relational todo),
  `_optimize_m2o_bypass_comodel_id_lookup`, `_merge_set_conditions` +
  `intersection`/`union`, `_optimize_same_conditions`, `_optimize_nary_sort_key`;
  the temporal conversions `_value_to_date`/`_value_to_datetime` (datetime→date,
  False, ISO strings, collections + all_dates, date→midnight with the explicit-tz
  UTC shift) and `_optimize_type_date` / `_optimize_type_datetime` (inequality
  shifting with microsecond truncation and overflow branches, in→range OR/AND with
  `not in` inversion); the `nary` `_optimize_step` (children optimize, flatten,
  sort, merge until shrink, skip-if-unchanged)

## Not ported (todo!() in code)
All behind unit orm-core (`crate::fields::FieldDef`, `crate::records::Records`,
`ModelRef` — the zero-sized placeholder in query.rs — replaced by `Records`):
- DomainCondition: `__get_field`/`_field` (condition.rs:34), `_optimize_step`
  (path decomposition, inherited fields, search methods, dispatch; :68/:83),
  `_optimize_field_search_method` (:118), `_as_predicate` (:130), `_to_sql`
  (:157), `_negate`'s `field.falsy_value` branch (condition_orm :168/:173)
- Domain: `optimize_full`'s `search_domain` context (domain.rs:588)
- optimize.rs: `condition_field_type`/`condition_field_name` (:165/:171),
  `_optimize_in_required` (:344), `_optimize_any_domain_at_level` (:398),
  `_optimize_type_selection` (:575), `_operator_hierarchy` (:587),
  `_operator_access_rule_domain` (:594), `_optimize_any_with_rights` (:601),
  `_optimize_x2m_in_operator` (:667), `_optimize_properties_date_datetime` (:676)
- domains.rs: `DomainCustom::_as_predicate`'s query fallback (:119)
- temporal.rs: the env-aware `parse_date(value, env)` branches for non-ISO /
  relative date strings (:70/:75/:135/:140/:198/:288) — ISO strings are fully ported
- query.rs: `ModelRef._table`/`_table_sql` (:127/:135/:211), `get_result_ids`/
  `len` execution (:534/:611), `TableSQL.id`/`get` with a model (:734/:744),
  `_sudo` (:758), `_join` (:777), `_name` repr (:785), `FieldSQL::property` (:825)

## Dropped (no Rust equivalent needed)
- types.py `ModelType` TypeVar — no per-model generics; ORM methods take `Records`
- types.py re-exports (Domain, Environment, Field, NewId, BaseModel, Registry) —
  annotation conveniences; the Rust modules import their own modules directly
- types.py `IdType`'s `str` arm — record ids are integers in the Rust contract
- utils.py `Prefetch.__AlwaysHash` — every `Prefetch` variant is hashable, so
  `Prefetch::union` dedups with `PartialEq` (same dict semantics)
- utils.py `Reversible`/`Collection` ABC machinery — `iter()`/`reversed()` return
  `Vec`s (each Python call site consumes the generator at most once)
- domains.py `__add__`/`__radd__` list concatenation — Python-list back-compat;
  Rust callers combine with `&` / build `Value` lists via `iter_legacy`
- domains.py `__hash__` raising — the port simply has no `Hash` impl
- domains.py `__bool__`/`__iter__`/`__len__` dunders of Query — folded into
  `is_empty`, `iter_legacy`, async `len`/`get_result_ids`
- query.py `__copy__` — `Query` is a cheap handle; `clone()` copies the shared
  state handle (joins/where/order lists stay shared, like the Python shallow copy
  plus the explicit sub-list copies — callers mutate through the handle)
- query.py DeprecationWarnings (str where-clauses, `join`/`left_join`, str
  `order`) — the port takes `SQL` only; `join`/`left_join` are kept without the
  warnings
- domains.py `_field_instance` cache on conditions — re-resolved per use; the
  memoization returns with orm-core's `FieldDef`
- Python tz-aware datetimes in `_value_to_datetime` — `Value::Datetime` is always
  naive; the tz shift is threaded as an explicit `env_tz: Option<Tz>` parameter

## Deviations from the Python behaviour
- `NewId` equality/hash is uuid identity (Python compares origin/ref payloads) —
  per the unit contract; bare-`NewId` sort ties break on the uuid (Python is
  inconsistent there)
- `NewId`'s `__repr__` fallback prints the uuid hex (no object addresses); a
  `NewId` carried in a `Value` is truthy (non-empty object) unlike
  `bool(NewId) == False` — test ids through `Id::is_truthy`
- `OriginIds` skips a real id `0` where Python crashes (`0.origin`); ids are
  never 0
- `expand_ids` collects its source eagerly (every call site consumes it fully)
- `ReversibleComparator::lt` treats incomparable values as "not less" where
  Python raises TypeError
- Regex `$` accepts a trailing `\n` in Python but not in Rust
- `parse_field_expr` returns `Option` where Python raises ValueError (unit
  contract); callers turn `None` into their own error
- `CondValue::Set` covers both Python `set` and `OrderedSet` (one class for the
  condition-equality class check); `Value` cannot be `Hash`, so the ordered set
  keeps a `Vec` with `py_eq` membership (O(n) lookups; sets here are small)
- `Value::Null` conditions are normalized to `False` like Python's `None → False`
  in `checked()`; the legacy list of a condition whose value is a Query/SQL
  renders their repr strings (Python keeps the objects)
- `_optimize`'s unchanged-children check compares structurally where Python
  compares object identity (equivalent: the merges are deterministic)
- the prefetch objects (`utils.rs`) consult the field cache at call time through
  an injected `FieldCacheGetter` closure returning a cloned snapshot — same
  timing as Python's lazy lookup, at the cost of the snapshot
- `SQL_OPERATORS` values are real `SQL` objects; the read-group time granularities
  are real `RelativeDelta`s

## Dependencies added
- none (uuid, regex, once_cell, indexmap, chrono, chrono-tz are already in the
  unit crate's list)

## For the integrator
- `odoo_tools` paths: every file that uses odoo-tools has
  `#[allow(unused_imports)] use crate::odoo_tools as odoo_tools;` so the unit
  scratch crate resolves the dependency; add one line `pub use odoo_tools;` to
  `crates/core/odoo-orm/src/lib.rs` (re-export of the extern crate) — or delete
  those import lines — and the real crate compiles them unchanged otherwise
- Replace `ModelRef` (query.rs) with `Records` (unit orm-core) and swap the
  todo!()s listed above; orm-core's `fields.rs` already exists in the repo but is
  not part of this unit's build yet — the call sites are ready to take
  `FieldDef` (equality/hash by field identity through one `Arc` per field, see
  `utils.rs::PrefetchField`)
- `Query`'s `get_result_ids`/`len` run `env.execute_query` once orm-core lands
  (async; the memoized paths are already complete and tested)
- `safe_eval::tests::unsafe_policy_defaults_to_disable` (unit tools-c, odoo-tools)
  fails in this unit's build: the base-crate config now defaults `unsafe_policy`
  to `"log"` — faithful to Python (`tools/config.py`, `my_default='log'`) — so
  the correct expectation is `UnsafePolicy::Log`, not `Disable`. The failing test
  is not part of orm-domain.

## Verification
- `u.cmd orm-domain check`: zero errors, zero warnings
- `u.cmd orm-domain test`: 280 passed, 1 failed (the tools-c safe_eval test
  above); the orm-domain tests cover the domain parsing/combination/algebra,
  the operator tables, the portable condition optimizations, the set merges and
  the nary adapter, the sort key, the temporal conversions and date/datetime
  optimizations, the query SQL generation (clauses, joins, select/subselect,
  set_result_ids) and the prefetch machinery of step 1
