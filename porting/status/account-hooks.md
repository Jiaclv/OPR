# account-hooks
- Crate: odoo_addon_account (`crates/addons/account/src/hooks.rs`)
- Source: addons/account/__init__.py (the whole file: the hook functions
  `_set_fiscal_country` :4, `_create_batch_payment_sequence` :13,
  `_account_post_init` :22 — the manifest's `post_init_hook` — plus the
  `from . import …` statements at the end, which are the `lib.rs`
  submodules)
- Status: complete — the manifest names `post_init_hook:
  '_account_post_init'` and no pre-init / uninstall hook

## Ported
- hooks.rs: the three functions.
  - `_account_post_init` (the `post_init_hook`): calls the two helpers in the
    Python order; `hooks()` returns it as `post_init`, the other slots `None`.
  - `_set_fiscal_country` (private): `env['res.company'].search([])` then
    `._compute_account_tax_fiscal_country()` on the result.
  - `_create_batch_payment_sequence` (private):
    `env['res.company'].search([('batch_payment_sequence_id', '=', False)])`
    then `._create_batch_payment_sequence()`.
  The helpers keep their Python names and take the `Environment`
  (`&odoo_orm::environments::Environment`) like the Python `env` parameter.
- Tests (3, all passing): the manifest wiring; the full hook flow on a
  null-cursor fixture where the fake `res.company` overrides `_search` to
  return queued id batches (contract §11 tokens) — asserts the two searches
  (their domains, no limit, the `'id'` class-default order), the call order
  (`_compute_account_tax_fiscal_country` on [1, 2] then
  `_create_batch_payment_sequence` on [3]); and the empty-company flow (both
  helpers still run on the empty recordsets).

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- The submodule imports `from . import controllers / models / demo / wizard /
  report / tools` (and the pylint comment) — they are the `lib.rs` module
  declarations of the crate.

## Deviations from the Python behaviour
- Python passes the `Environment` to the hook; the port passes an empty
  recordset carrying it (`AddonHook`, `odoo_orm::addon`); the helpers take the
  `Environment`, as in Python.
- Test fixture only: the fake `res.company` implements `_search` with queued
  batches so the flow reaches the recordset methods without a database (a
  plain search on the null cursor always returns no rows, because
  `_fetch_query` reads them from the cursor); the real `_search` of the ORM is
  untouched.

## Dependencies added
- none (only `odoo`, `odoo-orm` and the dev-dependency `tokio`, already in the
  unit crate).

## For the integrator
- Nothing to rewrite: `_compute_account_tax_fiscal_country` and
  `_create_batch_payment_sequence` are already ported on `res.company` (unit
  account-mdl-company_2) and reached through `recs.call`.
## Integration pass (account-integration, 2026-12-23)
- Wired by the lead: `lib.rs` declares `mod hooks;` and `addon().hooks` returns
  `hooks::hooks()` (the `post_init_hook` of the manifest).
