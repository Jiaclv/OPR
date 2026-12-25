# account-mdl-company
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/company.py (lines 1-70: module-level content)
- Status: complete (no `todo!()`)

## Ported
- company.rs: the module-level content of the file — `MONTH_SELECTION`,
  `PEPPOL_DEFAULT_COUNTRIES`, `PEPPOL_MAILING_COUNTRIES`, `PEPPOL_LIST` (the
  Python concatenation is computed in `peppol_list()` over the two tables),
  `STORNO_MANDATORY_COUNTRIES`, `STORNO_OPTIONAL_COUNTRIES`,
  `INTEGRITY_HASH_BATCH_SIZE`, `SOFT_LOCK_DATE_FIELDS`, `LOCK_DATE_FIELDS`
  (all `pub`, the canonical home for the imports of `res_config_settings`,
  `account_peppol`, `l10n_dk`, `account_lock_exception`,
  `account_accountant`), plus the meta tests and the empty `defs()` (the
  range declares no class — `class ResCompany` starts at company.py:73).

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- The Python `import` statements of lines 1-17 — they resolve to:
  `MAX_HASH_VERSION` → `account_move.rs`, `ACCOUNT_DOMAIN` → `product.rs`,
  `_ref_vat` / `company_default_for` → the base addon (transcribed by
  `company_2.rs` until base is integrated), `Domain` → `Value` domains,
  `date_utils` / `format_list` / `SQL` / `is_html_empty` / `format_date` /
  `relativedelta` / `calendar` → `odoo_tools` / `chrono` (only used inside
  the class body, i.e. the other units' ranges).

## Deviations from the Python behaviour
- `PEPPOL_LIST` is `peppol_list(): Vec<&'static str>` instead of a static
  concatenation (Rust has no const `+` between slices); the order and the
  membership semantics are the Python ones (tested).
- The Python sets `STORNO_MANDATORY_COUNTRIES` / `STORNO_OPTIONAL_COUNTRIES`
  are slices — membership (`in`) and the `company.py:598` union work the same.
- No `use odoo::prelude::*;` in this file: the range declares only plain
  string constants and the unused prelude import would warn (the project rule
  "every file starts with the prelude" is not applicable to a constants-only
  file).

## Dependencies added
- none

## For the integrator
- Replace the transcribed copies in `company_2.rs` (MONTH_SELECTION,
  STORNO_MANDATORY_COUNTRIES, STORNO_OPTIONAL_COUNTRIES,
  INTEGRITY_HASH_BATCH_SIZE, SOFT_LOCK_DATE_FIELDS, LOCK_DATE_FIELDS) with
  imports of `crate::models::company::{..}`; the integrator wires it (unit
  crates cannot see each other).
- `MAX_HASH_VERSION` / `ACCOUNT_DOMAIN` stay in `account_move.rs` /
  `product.rs`; `_ref_vat` / `company_default_for` belong to the base addon's
  units.
## Integration pass (account-integration, 2026-12-23)
- Nothing to change here; `company_2.rs`, `account_lock_exception.rs` and
  `product.rs` re-export this file's constants instead of their transcriptions.
