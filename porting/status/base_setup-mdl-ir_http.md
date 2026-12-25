# base_setup-mdl-ir_http
- Crate: odoo_addon_base_setup (`crates/addons/base_setup/src/models/ir_http.rs`)
- Source: addons/base_setup/models/ir_http.py, kpi_provider.py, res_config_settings.py, res_users.py
- Status: complete — every Python symbol is ported; the only gaps are the
  `config_parameter` / `implied_group` field attributes, which have no slot in
  the ORM's `FieldDef` (they are declared without them, exactly like the web
  addon's settings extension did), and no `todo!()` in the code.

## Ported
- ir_http.rs: the four `ModelDef`s in the import order of the Python
  `models/__init__.py` — `IrHttp` (pure `_inherit = 'ir.http'` extension,
  abstract) with `session_info` (super + `show_effect` for internal users via
  `ir.config_parameter.get_bool`), `KpiProvider` (`kpi.provider`, abstract,
  `_description`) with the documented `get_kpi_summary` `@api.model` hook
  returning `[]`, `ResConfigSettings` (`res.config.settings`, transient) with
  all 28 fields in the Python declaration order (the 16 `module_*` booleans
  with their labels, the `company_id` m2o with the `env.company` default as
  the registered `_default_company_id` method, `is_root_company`,
  `report_footer` related html, `group_multi_currency`,
  `external_report_layout_id` related m2o, `show_effect`, the four computed
  counters, `company_name` / `company_country_code` /
  `company_country_group_codes` related fields and
  `profiling_enabled_until`) and all 9 methods (`open_company`,
  `open_new_user_default_groups` with the group/xml-id creation and the
  `views` tuple, `@api.model _prepare_report_view_action`,
  `edit_external_header`, the five `@api.depends('company_id')` computes),
  and `ResUsers` (`res.users`) with `@api.model web_create_users` (the
  email normalization through `odoo_tools::mail::parse_contact_from_email`,
  the Discuss-installed guard, the deactivated-user reactivation search, the
  new-email creation loop with `signup_valid`).
- Helpers kept testable: `company_informations_string` (the exact conditional
  formatting of `_compute_company_informations`, double space before the VAT
  included — Python's `': '` + `'%s %s'`) and `set_difference_in_order`
  (`set(emails) - set(mapped('email'))`, first-occurrence order).
- Tests (5, all passing): the defs() order/metas, the settings fields and
  method registrations with their decorators, the other three classes'
  registrations, the company-informations string shapes, the email set
  difference.

## Not ported (todo!() in code)
- none.

## Dropped (no Rust equivalent needed)
- The `config_parameter` attributes of `show_effect` /
  `profiling_enabled_until` and the `implied_group` of
  `group_multi_currency` — no slot in `FieldDef` (the port's base
  `res.config.settings` treats every field as attribute-less, so the fields
  would not be applied on execute anyway); noted for the ORM to grow a slot.
- The `default=lambda self: self.env.company` lambda — registered as the
  `_default_company_id` `@api.model` method (the calling convention cannot
  carry a lambda), per the contract §13 mapping.
- The `_()` translation calls — the English text as written.

## Deviations from the Python behaviour
- `set(emails) - set(...)` keeps first-occurrence order instead of Python's
  arbitrary set order (the mail units' convention).
- `session_info` mutates the dict the super returned and re-wraps it; the
  Python mutates the same dict in place — identical externally.

## Dependencies added
- none.

## Integration pass (base_setup-integration, 2026-12-25)
- The crate compiled and tested as a whole: this unit is the crate's only
  model module and `models.rs::all()` already aggregates it in the Python
  import order. **No code change** was needed in this file (the
  integration-pass edit of this crate was in controllers/kpi.rs — see
  base_setup-ctl-kpi.md).
- `u.cmd base_setup-integration check`: zero errors, zero warnings.
  `u.cmd base_setup-integration test`: 9 passed, 0 failed, 1 ignored.

## For the integrator
- Nothing outside this file. `session_info` calls `super()`, which resolves
  at runtime through the composed `ir.http` chain (base/web).
