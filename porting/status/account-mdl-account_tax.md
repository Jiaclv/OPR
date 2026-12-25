# account-mdl-account_tax
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: account/models/account_tax.py L1-51
- Status: complete

## Ported
- account_tax.rs: the `TYPE_TAX_USE` module constant (L16-20) with the
  `type_tax_use_selection()` helper, and the complete `AccountTaxGroup`
  class (`account.tax.group`, L23-51): `ModelDef` (meta `_name`/
  `_description`/`_order`/`_check_company_auto`, all 7 fields of
  L30-46), the methods `_default_company_id` (the
  `default=lambda self: self.env.company` of `company_id`, L32),
  `_check_company_domain` (the
  `_check_company_domain = models.check_company_domain_parent_of` class
  attribute, L28) and `_compute_country_id` (L49-51,
  `@api.depends('company_id')`), plus `defs()` and 12 tests.

## Boundary note
- The Python `class AccountTax` starts at L54, one line after this unit's
  range: no `account.tax` field, meta or `def` lies in L1-51, so the
  defining `ModelDef` of `account.tax` belongs to unit
  account-mdl-account_tax_2 (its plan range starts exactly at L54).
  account_tax_2 should register `ModelMeta::new("account.tax")` there.

## Not ported (todo!() in code)
- none — every symbol of L1-51 is ported.

## Dropped (no Rust equivalent needed)
- imports of L1-14 (`api, fields, models, _`, exceptions, tools, stdlib) —
  the Python file-level imports belong to the parts that use them; each
  sibling unit (account_tax_2..5) imports the Rust crates its range needs.
- the Python logger of `account_tax.py` (created in a later range) — not
  in L1-51.

## Deviations from the Python behaviour
- An empty many2one read (`group.company_id` without a company) yields
  `Value::Null` in the port where Python yields `False`; both are falsy, so
  the `or` fallback of `_compute_country_id` behaves identically. The test
  asserts truthiness instead of `== False`.
- `name` and `preceding_subtotal` keep `translate=True` as
  `TranslateSpec::Bool(true)`; the port's translations are data (the
  `html_translate` callable of `description` concerns the `account.tax`
  fields of account_tax_2).

## Dependencies added
- none (only `odoo`, `odoo-orm` and the crate's existing list).

## For the integrator
- account_tax_2 (and any other user of `TYPE_TAX_USE`, e.g. via the field
  `type_tax_use` of `account.tax`) may point back to
  `account_tax::TYPE_TAX_USE` / `account_tax::type_tax_use_selection()`
  instead of transcribing them.
- `_check_company_domain` of `account.tax.group` is registered as the
  method `Method::new("_check_company_domain", ...)`, mirroring
  `account_journal` — the schema of the port; nothing to wire.
## Integration pass (account-integration, 2026-12-23)
- This file now also carries the *defining* `AccountTax` `ModelDef`
  (account_tax.py:54-62: `_name`, `_inherit = ['mail.thread']`, `_description`,
  `_order`, `_check_company_auto`, `_rec_names_search` and the
  `_check_company_domain = models.check_company_domain_parent_of` assignment) â€”
  the plan range of this unit stopped at line 51, so the class statement had no
  owner until the integration; `defs()` registers it before `AccountTaxGroup`.
