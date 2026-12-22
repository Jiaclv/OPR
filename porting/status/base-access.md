# base-access
- Crate: odoo_addon_base (files `src/models/ir_access.rs`, `src/models/res_groups.rs`,
  `src/models/res_groups/res_groups_privilege.rs`)
- Source: `addons/base/models/ir_access.py`; `addons/base/models/res_groups.py` +
  `addons/base/models/res_groups_privilege.py`
- Status: complete — every class and method of the three Python files is ported,
  zero `todo!()` in the unit; the parts the port cannot carry are listed under
  Not ported / Dropped below.

## Ported
- ir_access.rs: the module constants (`CRUD_SELECTION`, `IN_SELECTION` —
  derived from `CRUD_SELECTION` like Python —, `OPERATION_NAME`,
  `ACCESS_ERROR_MESSAGE` with its `%(document_kind)s`/`%(document_model)s`
  substitution), `AccessInfo` (+ `AccessDomain` for the `Domain | str` union
  and `AccessInfosByModel` for the `defaultdict`), and the full `ir.access`
  model: fields (`kind`/`is_standard`/`for_*` with their compute closures and
  compute_sudo, `operation` selection from `CRUD_SELECTION`), the compute /
  inverse / constrains / onchange methods (`_compute_kind`,
  `_compute_is_standard`, `_compute_for` + the `for_*` field closures,
  `_inverse_for_operations` with its `or 'r'`, `_check_model_name`,
  `_check_domain` with the `skip_access` mapping and `safe_eval` +
  `Domain.validate`), `create` (the `with_operation` code filling, the
  `recompute_all` round, `super()` then cache clearing), `write`, `unlink`,
  `_clear_caches` (`invalidate_all` + `transaction.invalidate_access_cache("")`
  + `invalidate_ormcache("stable")`), `customize`, `_get_all_access`
  (search_fetch + per-model grouping + `ast.literal_eval`-style pre-evaluation
  via `const_eval` + `Domain::optimize`), `_get_access_context`,
  `_eval_context`, `_make_model_access_error` (message through
  `ir.model._get`, the groups list through `_get_groups_with_access`),
  `_get_groups_with_access` (the `map_conditions` extraction of the 'access'
  conditions, the TRUE/FALSE short-circuits, the recursive
  `groups_satisfying` walk over the domain tree, the `_inherits` parent
  intersection, the `sorted()`), `_make_record_access_error` (the log line,
  the `context_get` context switch, the debug-mode failing-records /
  failing-accesses sections, the multi-company resolution branches, the
  `records[:6]` slices, the `invalidate_recordset`), `_get_failed_accesses`
  (the permission-domain probe through `filtered_domain`, the group-ids
  reset, the per-access `is_failing`).
- res_groups.rs: the `res.groups` model — meta (`_rec_name='full_name'`,
  `_order='privilege_id, sequence, name, id'`, `_allow_sudo_commands=False`,
  the `check_api_key_duration` SQL constraint) and all 22 fields
  (`all_user_ids`/`all_implied_ids`/`all_implied_by_ids`/`disjoint_ids` as
  computed non-stored many2manys with `recursive`, the search / inverse /
  compute wiring); all 40 methods: the four constrains
  (`_check_disjoint_groups` with its ormcache('groups') invalidations and the
  chained `all_implied & all_implied_by.all_implied.disjoint` check,
  `_check_inherited_view_groups`, `_check_user_disjoint_groups` with the
  translated `ANY(%s)` SQL query and the flush the Python `to_flush` did,
  `_check_at_least_one_administrator`), `_unlink_except_settings_group`
  (ondelete, at_uninstall=False), `_compute_full_name` (sudo pairing +
  `short_display_name` context), `_search_full_name` (the
  privilege/group split, `make_operand`, the `any!` subdomain, the OR),
  `_search` (the `full_name` order branch: base search, `sorted`,
  slicing, `_as_query`), `write` (the `-`-name check, the ir.access cache
  invalidations, the reversed user write + `_log_group_changes` wire payload,
  the `apply_regular_group` sentinel check, the internal-group-ids
  comparison + `_recompute_user_share`), `create`, `unlink`, `_ensure_xml_id`,
  `_compute_all_user_ids` + `_inverse_all_user_ids` (with its UserError) +
  `_search_all_user_ids`, the implied/implied_by counts and closures and
  their searches (`any`/`not any` domain resolution included),
  `_get_user_type_groups`, `_compute_disjoint_ids`, `_apply_group`,
  `_remove_group`, `_get_internal_group_ids`, `_get_light_group_xmlids`,
  `_apply_group_regular` (the light/regular sets, the
  privilege-rank ordering with the `pid and index` key, the per-privilege
  dedup, the `set(ids) != set(implied_by)` guard and the sentinel context),
  `_is_light_groups`, `_reduce_to_light_groups` (the light intersection, the
  same-privilege intermediate selection and ranking, the `[:1]` union),
  `_compute_view_group_hierarchy`, `_get_view_group_hierarchy` (groups /
  privileges with the `(count, sequence, id)` sort, categories with the
  `sequence` sort and the `group_ids` filter — ormcache('groups',
  'self.env.lang')), `_get_group_definitions` (the data dict + the
  `SetDefinitions` rebuild), `_is_feature_enabled`, the two counts and the
  four action methods.
- res_groups/res_groups_privilege.rs: the `res.groups.privilege` model (meta,
  all 6 fields, the `placeholder` / `sequence` defaults).
- Registered-method lists + field lists are asserted against the Python order
  by tests.

## Registered methods the ORM layer calls (names, params, wire forms)
- `ir.access._get_all_access()` — ormcache('stable'); returns
  `{model_name: [[id, group_id, operation, domain], ...]}` — `group_id` as
  `false` when unset, `domain` as the legacy list of the pre-evaluated Domain
  or the raw string; consumed by `odoo-orm/src/models_access.rs`
  (`_access_domain`) — the wire shape it documents matches.
- `ir.access._eval_context()` — @model; returns the context dict
  (`user` is `null`, `time` the wrapped time module, `company_ids`,
  `company_id`); consumed by `models_access.rs`.
- `ir.access._make_model_access_error(model_name, operation)` — @model;
  returns the message `Str` (the caller wraps it in `OdooError::access`).
- `ir.access._make_record_access_error(model_name, ids, operation)` — @model;
  returns the message `Str` (the recordset travels as `(model_name, ids)`).
- `ir.access._get_access_context()` — returns the `allowed_company_ids` list.
- `ir.access._get_groups_with_access(model_name, operation)` — returns the
  groups recordset.
- `ir.access._get_failed_accesses(model_name, ids, operation)` — returns the
  ir.access recordset.
- `ir.access._clear_caches()` — called by `res.groups.write/create/unlink`.
- `res.groups._get_group_definitions()` — @model, ormcache('groups'); returns
  the **data dict** `{group_id: {"refs": [...], "supersets": [...],
  "disjoints": [...]}}` (keys stringified) — the convention
  base-ir-ui-view-base expects; `set_definitions_from_value` rebuilds
  `odoo_tools::set_expression::SetDefinitions` from it (pub in both files).
- `res.groups._get_view_group_hierarchy()` — @model, ormcache('groups',
  'self.env.lang'); data dict, group/privilege keys stringified.
- `res.groups._search*` / `_search_full_name` / `_search_all_user_ids` /
  `_search_all_implied_ids` / `_search_all_implied_by_ids` — return the
  legacy list form of their domain.

## Not ported (todo!() in code)
- none — the unit carries no `todo!()`.

## Dropped (no Rust equivalent needed)
- The `compute_sql` field parameter (fields.py) — the port's `FieldDef` has no
  such parameter. The three bodies (`_compute_sql_kind` ir_access.py:133,
  `_compute_sql_is_standard` :147, `_compute_sql_for` :165) are kept as free
  functions (`#[allow(dead_code)]`, tested against a `TableSQL`) and are not
  registered as methods.
- `_clear_cache_name = 'groups'` / `_clear_cache_on_fields = {'implied_ids',
  'implied_by_ids'}` class attributes of res.groups (res_groups.py:20-21) — no
  `ModelMeta` parameter; the ported `write` invalidates the access caches
  itself (`ir.access._clear_caches`), as the Python `write` does.
- `stack_info=_logger.isEnabledFor(logging.DEBUG)` of the access-denied log
  (ir_access.py:416) — the log crate has no stack-info flag.
- Python's generator return of `_get_access_context` — the port returns the
  single yielded tuple as a list value.
- The `models.Constraint` of res.groups is ported as a `SqlConstraint` (same
  name/definition/message); nothing dropped there.

## Deviations from the Python behaviour
- `_get_all_access` returns a serialized wire form (see above) instead of a
  `frozendict` of `AccessInfo` tuples; internally the same data is kept as
  `AccessInfo` values with real `Domain` objects. `group_id` travels as
  `false` when unset.
- The pre-evaluation catch is broader than Python's `except ValueError`:
  `const_eval` / `Domain::new` / `optimize` failures all keep the raw string
  and log at debug level (Python would let a `SyntaxError` propagate).
- `_eval_context` puts `null` under `'user'`: Python puts the user recordset
  there and the port cannot hold one in a `Value` (contract §13); domains
  referring to `user.…` fail evaluation instead of resolving. `time`,
  `company_ids`, `company_id` are carried.
- `_make_model_access_error` / `_make_record_access_error` return the message
  string instead of an `AccessError` object, and the recordset travels as
  `(model_name, ids)`; the `exception.context = {'suggested_company': ...}`
  payload of `_make_record_access_error` is dropped (an `OdooError` has no
  context attribute) — the multi-company resolution text keeps the
  information.
- The negative-operator `NotImplemented` of `_search_full_name` /
  `_search_all_user_ids` / `_search_all_implied(_by)_ids` becomes an internal
  error (`OdooError::internal`) — the calling convention has no
  `NotImplemented` channel.
- Domain introspection happens through the **legacy list form**:
  `DomainCondition`/`NaryDomain` fields are crate-private, so
  `skip_to_access` reads a condition via
  `Domain::from(condition).iter_legacy()` (its single triple) and
  `_get_groups_with_access` walks the domain through a `DomTree` parsed from
  `iter_legacy()`. A `Domain(condition.value)` failure inside `skip_to_access`
  (internal operators in a subdomain list) cannot travel out of the sync
  mapping — the condition is kept unmapped and the failure surfaces later at
  `validate()` (Python raises earlier with a different message).
- `_check_domain` converts every evaluation failure to the
  `ValidationError("Invalid domain …: …")` (Python catches `Exception` around
  the same block — equivalent).
- `_search_all_implied_by_ids` decides `isinstance(value, Domain)` from the
  wire form: a non-empty list whose every item is a 3-element list is a
  domain, anything else must be an id list.
- The wire forms of the id-keyed dicts are stringified (`view_group_hierarchy`
  groups/privileges, `_ensure_xml_id` result, `_log_group_changes`'s
  `old_group_ids`); Python keys them by int. `_get_classified_fields`'s
  `implied_group` recordset is read as its id.
- `REGULAR_VALUE = object()` becomes the constant string
  `REGULAR_VALUE` (`"__base_res_groups_regular_value__"`), written and checked
  only by this module.
- `_apply_group_regular`'s sort key `(pid and index)` is computed as
  `(has_privilege, rank)` and sorted stably (Python sorts a *set*, so the
  order of the equal-key `False`/`0` entries was already arbitrary; the
  ported selection result is the same set of ids).
- `_check_user_disjoint_groups` flushes `res.groups.user_ids` and
  `res.users.active` through `flush_model` before the query (Python's
  `execute_query(..., to_flush=...)`).
- `_unlink_except_settings_group` reads `classified['group']` entries as
  `[name, groups, implied_group_id]` triples over the wire.
- `_get_user_type_groups` / `_is_light_groups` drop the possible `None`
  entries of Python's `{get_id(xid) for ...}` set — the subset checks are
  unaffected.
- `_reduce_to_light_groups` / the privilege `group_ids` sort rank groups via
  the cached hierarchy data and a stable sort, like Python's
  `sorted(..., key=...)`.
- `_search` of res.groups: `super().search(domain)` is spelled with the base
  `Records::search` (the calling convention's `call_super` only walks one
  method name); the returned `Query` is serialized as its SQL text, like the
  base `_search` registered form.
- `_apply_group` / `_remove_group` take the implied group as its id (Python
  passes a recordset).
- The computed many2many fields (`all_user_ids`, `all_implied_ids`,
  `all_implied_by_ids`, `disjoint_ids`) are declared with empty relation /
  column strings, exactly Python's `fields.Many2many('res.users')` without
  relation; they are non-stored (computed), so the port's setup nulls the
  relation (`many2many_setup_relation`).
- The mutual recursion `_get_group_definitions` ↔ `_compute_disjoint_ids`
  (the definitions read `disjoint_ids`, whose compute calls
  `_get_group_definitions` again) is ported with the same structure; the
  port's ormcache wrapper is not re-entrant, like Python's ormcache — a cold
  call reaching the `disjoint_ids` compute recurses in both implementations.

## Dependencies added
- none (the crate list is untouched; `odoo-tools`' `set_expression`,
  `safe_eval`, `sql` and the ORM's `domains` / `records` / `models_search`
  APIs are already workspace deps).

## For the integrator
- Nothing to replace in `odoo-orm`: `models_access.rs` already calls the
  `ir.access` methods dynamically and the wire shapes match its comments
  (`_get_all_access`, `_eval_context`, `_make_model_access_error`,
  `_make_record_access_error`). `_get_access_context` /
  `_get_groups_with_access` / `_get_failed_accesses` / `_clear_caches` are
  registered with the Python names should any other unit need them.
- The res.users / res.config.settings / ir.model / ir.model.data /
  ir.ui.view / ir.module.category methods called dynamically here belong to
  the res-users, base-res-config, base-ir-model(-data), base-ir-ui-view and
  base-ir-module units: `context_get`, `_get_group_ids`, `has_group`,
  `_has_group`, `_is_internal`, `_log_group_changes`, `_recompute_user_share`,
  `_check_at_least_one_administrator`, `_get_classified_fields`, `_get`,
  `create`, `_check_groups`.
- `res.groups.privilege` lives in `src/models/res_groups/res_groups_privilege.rs`
  and is merged into `res_groups::defs()` — the aggregator needs no change.
- `set_definitions_from_value` is duplicated in `ir_access.rs` and
  `res_groups.rs` (the unit files may not reference each other); the
  integrator may move one copy next to the other.
- The Python test files (`base/tests/test_res_groups.py`, and the access tests
  live in `test_res_users_has_group.py` / `test_res_groups_data.py` — there is
  no `test_ir_access.py` in this tree) are all `TransactionCase`; only their
  pure-logic parts are ported as unit tests (28 `#[test]`/`#[tokio::test]`,
  all passing without a database).

## Verification (unit phase)
- `u.cmd base-access check`: **passes — zero errors, zero warnings**.
- `u.cmd base-access test`: **28 passed, 0 failed, 0 ignored** (plus 0
  doctests).
