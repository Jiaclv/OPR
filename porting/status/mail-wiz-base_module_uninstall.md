# mail-wiz-base_module_uninstall
- Crate: odoo_addon_mail (`crates/addons/mail/src/wizard/base_module_uninstall.rs` + `base_module_uninstall/` submodules)
- Source: mail/wizard: base_module_uninstall.py (13), base_partner_merge_automatic_wizard.py (32), mail_activity_schedule.py (528), mail_activity_schedule_summary.py (17), mail_blacklist_remove.py (22)
- Status: complete (one todo!() tail, see below)

## Ported
- base_module_uninstall.rs: the unit entry — module declarations, the dynamic-call
  helpers (`ret_value`, `ret_records_of`, `ids_of_value`, `rec_ids_value`, `id_or_false`),
  `defs()` in Python file order, entry tests.
- base_module_uninstall/base_module_uninstall.rs: `BaseModuleUninstall`
  (`_inherit = 'base.module.uninstall'`) — `_get_models` (super + `filtered('is_mail_thread')`).
- base_module_uninstall/base_partner_merge_automatic_wizard.rs:
  `BasePartnerMergeAutomaticWizard` (`_inherit = 'base.partner.merge.automatic.wizard'`) —
  `_log_merge_operation` (super + the merged-partners message posted on the
  destination thread through `message_post`) and `_action_next_screen` (super runs,
  the `mail.tools.discuss.Store` tail is todo).
- base_module_uninstall/mail_activity_schedule.rs: the `MailActivitySchedule`
  (`mail.activity.schedule`) model description (meta + all 26 fields in declaration
  order, `_batch_size = 500` as `_BATCH_SIZE`), `default_get`,
  `_default_plan_on_demand_user_id` (the `default=lambda self: self.env.user`),
  `get_model_options`, the plan-based scheduling API (`action_schedule_plan`,
  `_check_plan_templates_error/warning`), the activity-based API
  (`action_schedule_activities`, `action_schedule_activities_done`,
  `_action_schedule_activities`, `_action_schedule_activities_personal`) and the tools
  (`_get_phone_number`, `_get_phone_number_for_activity`, `_evaluate_res_ids`,
  `_get_applied_on_records`, `_get_plan_available_base_domain`,
  `_plan_filter_activity_templates_to_schedule`,
  `_get_activity_type_available_base_domain`, `_onchange_activity_user_id`); plus the
  local port of `parse_res_ids` (mail/tools/parser.py) and the recordset
  encodings of the dynamic calls.
- base_module_uninstall/mail_activity_schedule_computes.rs: the 21 compute /
  onchange / constraint methods of the wizard (`_compute_res_model_id`,
  `_compute_res_ids`, `_compute_company_id`, `_compute_error`, `_compute_is_batch_mode`,
  `_compute_plan_available_ids`, `_compute_plan_id`, `_onchange_plan_id`,
  `_compute_plan_date`, `_compute_plan_schedule_line_ids`,
  `_compute_activity_type_available_ids`, `_compute_activity_type_id`,
  `_onchange_activity_type_id`, `_compute_date_deadline`, `_compute_summary`,
  `_compute_phone`, `_compute_note`, `_compute_activity_user_id`,
  `_compute_activity_role_id`, `_check_consistency`, `_check_res_ids`).
- base_module_uninstall/mail_activity_schedule_summary.rs:
  `MailActivityScheduleSummary` (`mail.activity.schedule.line`) — meta (order,
  rec_name, transient) and the 5 fields; no methods.
- base_module_uninstall/mail_blacklist_remove.rs: `MailBlacklistRemove`
  (`mail.blacklist.remove`) — `email` / `reason` fields and
  `action_unblacklist_apply` (the reason `Markup` message travels as the html
  string, `null` for Python `None`; the `mail.blacklist._remove` call is dynamic).
- Tests: 18 unit tests (the defs order, the metas, the field/method tables of both
  wizard models, `parse_res_ids` shapes incl. the `ast.literal_eval` ValidationError
  cases, the `res_ids` Text format (`f"{context['active_ids']}"` → the Python list
  repr), the legacy forms of the two available-base domains, the merge message
  formatting, the unblacklist message rendering, the dynamic-call helper shapes on a
  null-cursor fixture). `u.cmd mail-wiz-base_module_uninstall test`: 18 passed,
  0 warnings.

## Not ported (todo!() in code)
- `BasePartnerMergeAutomaticWizard._action_next_screen` (tail) —
  base_partner_merge_automatic_wizard.py:32: `Store().delete(...).get_client_action(...)`
  needs `mail.tools.discuss.Store` (mail tools unit); the `super()._action_next_screen()`
  call before it is kept and runs.

## Dropped (no Rust equivalent needed)
- `_batch_size` as a class attribute — a unit constant `_BATCH_SIZE` (`const` naming;
  the leading underscore keeps the Python name visible).
- The `filter(None, ...)` generator objects of `_check_plan_templates_error/warning`
  — the port returns the filtered list as a `Value` array directly.

## Deviations from the Python behaviour
- Recordsets travelling through dynamic calls are encoded ids (empty → `False`),
  except `_get_applied_on_records`, which encodes `[model, [ids]]` (or `False` for
  Python's `None`) so that `_check_plan_templates_error/warning` can tell `None`
  (Python: `TypeError` iterating it) from an empty recordset; the receivers decode
  with `applied_on_of_value` / `records_of_value`.
- `Domain.AND(...)` / `Domain.OR(...)` objects travel as their legacy domain list
  (`Domain::and_all`/`or_all` + `iter_legacy`): `_get_plan_available_base_domain` and
  `_get_activity_type_available_base_domain` return the domain `Value`.
- `_determine_responsible` (unit mail-mdl-mail_activity_mixin) gives the responsible
  as an id `Value` (`False` when empty); Python's `responsible.id` would be `None`
  there — same falsy semantics in the vals, different literal.
- `_compute_error` keeps the `errors` / `warnings` Python sets as `BTreeSet`s: the
  `<li>` items of the error/warning bodies are sorted, where Python's set order is
  arbitrary.
- `_compute_error` binds `applied_on` unconditionally-falsy when `res_model` is falsy
  (Python reads the unbound name there — a `NameError`); the plan branch then fails in
  `_check_plan_templates_*` the same way Python fails, with the "not iterable"
  internal error instead of the `NameError`.
- `parse_res_ids` returns a `Vec<i64>` (an empty one where Python returns the falsy
  value as is — the callers only test its truthiness and length); `ast.literal_eval`
  is `odoo_tools::cloc::py_literal_eval`; the translation call `env._(...)` of the
  error message becomes the English text.
- `parse_res_ids` (mail/tools/parser.py:10) is ported locally in
  mail_activity_schedule.rs: the tools file is not covered by any porting unit
  (porting/plans/mail-models.json lists only models and wizards); the port mirrors
  the Python text (`is_list_of(res_ids, int)` — Python bools count as ints, mirrored
  by accepting `Value::Bool`).
- `action_schedule_plan` / `_action_schedule_activities_personal` create the
  activities through the inherent `Records::create` (the same call shape as the
  `activity_schedule` port of unit mail-mdl-mail_activity_mixin); the `mail.activity`
  `create` override registered by unit mail-mdl-ir_ui_menu is not dispatched there.
- The message bodies built from `Markup(...)` concatenations are plain strings (no
  escaping added — Python does not escape either).
- `self.env._("...", ...)` translations are the English texts with `format!`.

## Dependencies added
- none (serde_json, chrono, log come from the crate's existing dependency list; the
  `ast.literal_eval` stand-in is `odoo_tools::cloc::py_literal_eval`, already in
  odoo-tools).

## For the integrator
- Give `_action_next_screen` its `Store().delete(self.partner_ids |
  self.dst_partner_id, as_thread=True).get_client_action(next_action=action)` tail
  when the mail tools unit ports `mail.tools.discuss.Store` (the super call and the
  `partner_ids | dst_partner_id` union are already written as comments in the body).
- `parse_res_ids` is duplicated locally (mail_activity_schedule.rs); hoist it next to
  a port of `mail/tools/parser.py` (or into a shared mail-tools module) when that
  unit exists, and dedupe with `mail_compose_message` if it needs it too.
- The `_determine_responsible` / `_get_date_deadline` /
  `_activity_schedule_create_vals` / `activity_schedule` /
  `_default_activity_type_for_model` / `_mail_get_operation_for_mail_message_operation`
  / `message_post` / `message_post`-via-`_remove` calls are dynamic
  (`recs.call(...)`): confirm the wire shapes with the units that own them
  (mail-mdl-mail_activity_mixin for the plan/template methods, mail-mdl-ir_ui_menu
  for `mail.activity`, mail-mdl-mail_thread_2 for the `(domain, operation)` pairs,
  mail-mdl-mail_alias_domain for `mail.blacklist._remove`).
- `action_schedule_plan` and `_action_schedule_activities_personal` use the inherent
  `create`; if the integrator prefers the MRO dispatch, replace with
  `recs.call("create", ...)` together with the mixin unit's `activity_schedule`.
