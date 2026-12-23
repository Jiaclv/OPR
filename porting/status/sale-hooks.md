# sale-hooks
- Crate: odoo_addon_sale (`crates/addons/sale/src/hooks.rs`)
- Source: addons/sale/__init__.py (the whole file: the hook functions
  `_post_init_hook` :9 — the manifest's `post_init_hook` — and the helpers
  `_synchronize_crons` :15, `_setup_downpayment_account` :21,
  `_setup_accrual_accounts` :27, plus the `from . import const, controllers,
  models, report, wizard` statements, which are the `lib.rs` submodules)
- Status: complete — the manifest names `post_init_hook: '_post_init_hook'`
  and no pre-init / uninstall hook; every function is ported with a body

## Ported
- hooks.rs: the four functions.
  - `_post_init_hook` (the `post_init_hook`): calls the three helpers in the
    Python order; `hooks()` returns it as `post_init`, the other slots `None`.
  - `_synchronize_crons` (private): for each `(param, cron_xmlid)` of
    `const.PARAM_CRON_MAPPING`, `env.ref(cron_xmlid, raise_if_not_found=False)`
    → `env.ref_(xmlid, false)`; when found,
    `cron.active = env["ir.config_parameter"].get_bool(param)` (the value
    unwrapped from the dynamic `call`'s `Ret`).
  - `_setup_downpayment_account` (private):
    `env["account.chart.template"]._load_pre_defined_data({"res.company":
    {"downpayment_account_id"}})` as the dynamic call.
  - `_setup_accrual_accounts` (private): the same with the two accrual
    account fields.
  The helpers keep their Python names and take the `Environment`
  (`&odoo_orm::environments::Environment`) like the Python `env` parameter.
- `PARAM_CRON_MAPPING` (sale/const.py): a local copy
  (`[("sale.async_emails", "sale.send_pending_emails_cron")]`) — see For the
  integrator.
- Tests (3, all passing): the manifest wiring; the full hook flow on a
  null-cursor fixture (fakes for `ir.model.data._xmlid_to_res_model_res_id`,
  `ir.cron.exists` / `check_access`, `ir.config_parameter.get_bool` and
  `account.chart.template._load_pre_defined_data`) asserting the call order
  (get_bool, then the two `_load_pre_defined_data`), the read parameter key
  `sale.async_emails`, `cron.active` written with the `get_bool` answer, and
  both specs verbatim; and the missing-cron flow (the xmlid resolves to
  nothing → `get_bool` never called, the two data loads still run).

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- The submodule imports `from . import const, controllers, models, report,
  wizard` — they are the `lib.rs` module declarations of the crate (const
  excepted, see below).

## Deviations from the Python behaviour
- Python passes the `Environment` to the hook; the port passes an empty
  recordset carrying it (`AddonHook`, `odoo_orm::addon`); the helpers take the
  `Environment`, as in Python.
- The `_load_pre_defined_data` specs are Python set literals; sets have no
  `Value`, so the field names travel as lists
  (`{"res.company": ["downpayment_account_id"]}`) — the shape the ported
  `account.chart.template._load_pre_defined_data` (unit
  account-mdl-chart_template_2) iterates.
- Test fixture only: the fake `ir.cron` declares its `id` / `active` fields
  with `setup_attrs` (contract §8), installs the port's base model methods and
  overrides `exists` (the null cursor has no rows) and `check_access`, and
  carries `log_access(false)` so `write` skips the log-access columns the
  fixture does not declare; the real `ir.cron` model unit is untouched.

## Dependencies added
- none (only `odoo`, `odoo-orm` and the dev-dependency `tokio`, already in the
  unit crate).

## For the integrator
- Point `PARAM_CRON_MAPPING` in hooks.rs at `crate::const::PARAM_CRON_MAPPING`
  once unit sale-tls-const ports `sale/const.rs` (currently a stub); the local
  copy is marked with this note in the code.
- Dynamic-call targets reached through `recs.call`, no rewriting needed:
  `account.chart.template._load_pre_defined_data` (already ported, unit
  account-mdl-chart_template_2), `ir.config_parameter.get_bool` and the
  `ir.model.data` / `ir.cron` machinery of `env.ref` (base units).
