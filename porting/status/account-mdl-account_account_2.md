# account-mdl-account_account_2
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: `addons/account/models/account_account.py` L1290-1560 (part 2 of the file; the class definition and the methods whose `def` is before L1290 belong to unit account-mdl-account_account)
- Status: complete
## Ported
- account_account_2.rs: pure extension `AccountAccount2` (`ModelMeta::extending(&["account.account"])`) registering the single method of the range, `_action_unmerge` (account_account.py:1290), with all its step-3 SQL statements (m2x fields, company-dependent jsonb fields, reference fields, many2one_reference fields, company-dependent dispatch/drop, ir.model.data xmlid split), the `_get_query_company_id` inner helper and the step-4 check_company write / step-5 chatter log.
## Not ported (todo!() in code)
- (none — the whole method body is ported; every cross-unit call goes through the dynamic `call` convention)
## Dropped (no Rust equivalent needed)
- `import contextlib` / `import json` — `contextlib.suppress(ValueError)` becomes an `Err(OdooError::Internal(_))` match in `get_query_company_id` (the port raises `_field_to_sql`'s ValueError as an internal error); `json.dumps` becomes `serde_json::to_string` over an insertion-ordered map (`json_map` helper).
- Nothing else: the range contains a single method.
## Deviations from the Python behaviour
- A recordset cannot travel inside a `Value` (contract §13), so the copy defaults of step 2 and the step-4 write values carry record **ids** (ids list, `False` for an empty many2one) instead of recordsets — the ORM conversion is the same as Python's.
- `json.dumps` output has no spaces after separators (`{"1":42}`), the Python one does (`{"1": 42}`); both parse identically as jsonb.
- `_message_log_batch(bodies=...)` is called with a `Value::Object` whose keys are the **stringified** record ids (a `Value::Object` has string keys; the Python dict is keyed by ints).
- Python iterates two `set` comprehensions (steps 2 and 4) in arbitrary order; the port iterates the model class fields in registry order (deterministic).
- `self.company_ids[0]` on an empty recordset (unreachable through `action_unmerge`, which rejects single-company accounts) raises the Python `IndexError` as `OdooError::internal("list index out of range")`; a missing model in `self.env[model]` raises `KeyError` as `OdooError::internal("KeyError: <model>")`.
## Dependencies added
- (none — `serde_json`, `chrono`, `regex`, `unicode-normalization` were already in the crate's dependency table)
## For the integrator
- The method calls, all dynamic through the runtime registry: `recs.call("_check_action_unmerge_possible", ..)` (registered by unit account-mdl-account_account), `recs.call("_get_html_link", ..)` and `recs.call("_message_log_batch", ..)` (mail.thread, unit of the mail addon), `corecord.call("_check_company_domain", ..)` (orm models_company). Nothing to replace once the units compile.
- The typed wrappers used (`copy(Some(vals))`, `write(vals)`, `search(&domain, 0, None, None)`, `filtered`, `filtered_domain`, `invalidate_all(true)`, `invalidate_recordset(None, true)`, `invalidate_model(None, true)`, `env.transaction().invalidate_ormcache("default")`, `TableSQL::get_field_sql`, `Query::new/select`) all exist in the committed ORM snapshot; no ORM gaps were hit.
## Integration pass (account-integration, 2026-12-23)
- Nothing to rewire: `_check_action_unmerge_possible` (unit account-mdl-account_account),
  `_get_html_link` / `_message_log_batch` (mail) and `_check_company_domain` (ORM) all
  dispatch through the composed registry once the crate is one unit.
