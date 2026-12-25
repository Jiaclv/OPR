# account-mdl-account_lock_exception
- Crate: odoo_addon_account
- Source: addons/account/models/account_lock_exception.py
- Status: complete

## Ported
- account_lock_exception.rs: `AccountLock_Exception` (`account.lock_exception`) as the
  `AccountLockException` `ModelDef` — all 13 Python fields (selections, m2o defaults
  `default=lambda self: self.env.user/.company` as `_default_user_id`/`_default_company_id`,
  the four computed/searched lock-date fields) and all 17 Python methods
  (`_compute_display_name`, `_compute_state`, `_compute_lock_dates`, `_search_state`,
  `_search_lock_date`, the four `_search_*_lock_date` wrappers,
  `_invalidate_affected_user_lock_dates`, `create` (@api.model_create_multi, with the
  vals preprocessing factored into `prepare_create_vals`), `copy`, `_recreate`,
  `action_revoke`, `_get_active_exceptions_domain` (@api.model),
  `_get_audit_trail_during_exception_domain`, `action_show_audit_trail_during_exception`)
  — no `todo!()` in the file; cross-model calls (`_get_html_link`, `_track_add`,
  `invalidate_model`, `has_group`, `env.ref`) are dynamic `recs.call` / `env` calls.
- 22 unit tests (`#[tokio::test]`/`#[test]`, null-cursor fixture with a minimal
  registry): meta/fields/methods wiring, `_search_state` domains for the three states
  (against `cr.now()`), `_search_lock_date` polish-notation domain and the four
  wrappers, `_get_active_exceptions_domain` with and without company lock dates,
  both compute methods, `_compute_display_name`, `copy` refusal, `_recreate` on the
  empty recordset, create-vals preprocessing, the audit-trail domain with and without
  user/dates, and the environment defaults.

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- `_company_id_end_datetime_idx = models.Index("(company_id, user_id, end_datetime)
  WHERE active IS TRUE")` (account_lock_exception.py:98) — the ORM's `ModelDef` has no
  slot for `models.Index` class attributes (`collect_table_objects` only carries
  `_sql_constraints`). The definition is preserved here for the integrator (below).

## Deviations from the Python behaviour
- Unsupported operators: Python `_search_state` / `_search_lock_date` return
  `NotImplemented`, which the domain machinery turns into `UserError("Unsupported
  operator on ...")` after trying the inverse operator (orm/domains.py:1112). The port
  raises an equivalent `OdooError::user` directly (the fallback machinery is not
  ported yet; for these methods the fallback never succeeds).
- `format_datetime(self.env, exception.end_datetime)` is resolved with
  `LangInfo::default_en_us()` — `odoo_tools::misc::get_lang` is itself a `todo!()`;
  the port's translations are data.
- The search methods return the domain in its legacy list form (`Ret::Value`), the
  shape the port's search methods use (same as `BaseModel._search_display_name`).
- `SOFT_LOCK_DATE_FIELDS` is declared locally as its literal value; the Python imports
  it from `account/models/company.py:60` (see "For the integrator").
- `_invalidate_affected_user_lock_dates` collects the changed fields into a
  `BTreeSet` (Python's set iteration order is unspecified; the fnames order has no
  observable effect).
- Class name `AccountLock_Exception` → `AccountLockException` (Rust style).
- The four `_search_*_lock_date` wrappers call the same-unit `_search_lock_date`
  function directly instead of dispatching by name (no base implementation exists to
  override).

## Dependencies added
- (none — `chrono`, `odoo-tools` were already on the crate's dependency list)

## For the integrator
- `SOFT_LOCK_DATE_FIELDS`: once `models/company.rs` (unit account-mdl-company) exports
  the constant, replace the local `pub static SOFT_LOCK_DATE_FIELDS` (and `date_max`)
  in `account_lock_exception.rs` with the shared one.
- `models.Index`: give `ModelDef`/`ModelMeta` a table-objects hook and register
  `Index` name `company_id_end_datetime_idx` (full name
  `account_lock_exception_company_id_end_datetime_idx`, definition
  `(company_id, user_id, end_datetime) WHERE active IS TRUE`, `unique = false`)
  for `account.lock_exception`.
- `create`'s chatter section dynamically calls `_get_html_link`, `_track_add`
  (mail.thread on `res.company`) and `invalidate_model`; `action_revoke` calls
  `has_group`; `action_show_audit_trail_during_exception` uses
  `env.ref("account.view_message_tree_audit_log")` — all behave as Python once the
  mail/base models are registered at runtime; they are not unit-testable in the
  unit crate (verified by inspection, no test written for those branches).
## Integration pass (account-integration, 2026-12-23)
- `_company_id_end_datetime_idx` is registered on the meta (`ModelMeta::index`,
  account_lock_exception.py:98).
- The local `SOFT_LOCK_DATE_FIELDS` is replaced by a re-export of
  `crate::models::company::SOFT_LOCK_DATE_FIELDS` (unit account-mdl-company); the
  local `date_max()` stays (it is a `datetime.date.max` helper, not a constant).
- The registry still has no slot for the deferred hook attributes the Python
  code sets; unchanged.
