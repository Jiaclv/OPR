# digest-mdl-digest
- Crate: odoo_addon_digest (`crates/addons/digest/src/models/digest.rs` + the
  `digest/` submodule directory)
- Source: addons/digest/models — digest.py (572), digest_tip.py (22),
  res_config_settings.py (10), res_users.py (19)
- Status: complete — every class and every method of the four Python files is
  registered; the bodies are ported except the three `todo!()` seams listed
  below (module icon lookup, the `format_decimalized_amount` currency branch
  is NOT one — it is available in odoo-tools and used)

## Ported
- digest.rs (entry): the module-per-Python-file layout and `defs()` listing the
  four classes in Python file order (`DigestDigest`, `DigestTip`, the
  `res.config.settings` extension, the `res.users` extension).
- digest/digest_digest.rs: the `DigestDigest` `ModelDef` (13 fields with their
  selection tables, related/compute/default attributes), the module constants
  (`ODOO_ICONS_CDN_URL`, `OVERRIDDEN_ICON_BY_MODULE`, the logger name), the
  `Value`-boundary helpers shared with the sibling submodules (`db_id`,
  `ids_of_value`, `rec_ids_value`, `ids_value_list`, `id_or_false`, `into_value`,
  `ret_value`, `ret_records`, `has_group`, `kpi_wrong_fields`), and the methods
  `_compute_is_subscribed`, `_compute_available_fields`, `_get_next_run_date`,
  `_get_next_periodicity`, `_compute_timeframes`, `_onchange_periodicity`,
  `create` (super + next-run-date scheduling), `_default_company_id` (the
  `default=lambda` of `company_id`, as the named default method of contract
  §13), `action_subscribe`/`_action_subscribe_users`,
  `action_unsubscribe`/`_action_unsubscribe_users` (sudo m2m union/difference),
  `action_activate`/`action_deactivate`, `action_set_periodicity`,
  `action_launch_test_wizard`, `_format_currency_amount`, `_check_daily_logs`
  (per-periodicity `relativedelta` limits + `res.users.log` search_count).
- digest/send.rs: `action_send`, `action_send_manual`, `_action_send` (the
  slowdown context, per-user lang, periodicity step-down and next-run-date
  write, the `display_notification` action dict), `_action_send_to_user` (the
  full render chain through `mail.render.mixin._render_template` /
  `_render_encapsulate` with the whole add_context, the `[self.id]` result
  lookup, the unsubscribe-token URL through `url_encode` + `urls::urljoin`,
  the three-step `email_from` fallback, the mail_values with List-Unsubscribe
  headers, the `mail.mail` create and the optional `send`),
  `_cron_send_digest_email`, `_get_unsubscribe_token` (the `tools.hmac`
  convention through `ir.config_parameter.get_str('database.secret')` +
  `odoo_tools::misc::hmac`), `_compute_tips` (the group/user_ids domain, the
  qweb render + `html_sanitize`, the consumed tips marking),
  `_compute_preferences` (the digest_slowdown and the two Markup preference
  paragraphs).
- digest/kpi.rs: `_get_kpi_compute_parameters` (the `(start, end, companies)`
  tuple, companies as ids per contract §14), `_raise_if_not_member_of`,
  `_compute_kpi_res_users_connected_value`,
  `_compute_kpi_mail_message_total_value`, `_compute_kpis` (the whole flow:
  KPI field selection, the wrong-fields warning, the module/icon table, the
  sequence sort, the `ir.model.fields._get` fullname lookups, the three
  timeframes with the current/previous digests, the AccessError skip, the
  margin, the monetary/float formatting, the kpi_col{1..3} updates and the
  failed-KPI filter), `_calculate_kpi` (`calculate_kpi_domain` + the
  `_read_group` call with the cross-company and per-company branches),
  `_get_company_field`, `_get_all_kpi_fields` (`all_kpi_fields_of`),
  `_get_kpi_custom_settings`, `_get_margin_value`.
- digest/digest_tip.rs: the `DigestTip` `ModelDef` (fields, `_order`, the
  `default=lambda self: self.env.ref('base.group_user')` as
  `_default_group_id`).
- digest/res_config_settings.rs: the transient `res.config.settings` extension
  with `digest_emails` / `digest_id`.
- digest/res_users.rs: the `res.users` extension — `digest_ids` and the
  `create` override (super, the `ir.config_parameter.get_bool/get_int` reads,
  the `share = False` filtered_domain, the default-digest subscription).
- Tests (13, all passing): the field/method registration against the Python
  definitions (order, decorators, selection tables, related/readonly), the
  `defs()` order and the two pure extensions, the periodicity chain and next
  run date (incl. the month clamp), the timeframes table for a fixed start,
  the currency formatting, `kpi_wrong_fields`, `get_company_field_impl`,
  `all_kpi_fields_of` (incl. an `x_kpi_` field), `get_margin_value_impl`
  (positive/negative/zero/rounding), `calculate_kpi_domain` (company leaf,
  cross-company, falsy additional domain) and `_compute_available_fields` on
  the `Cursor::null` environment with seeded cache values.

## Not ported (todo!() in code)
- `digest.py:313` `modules.module.get_module_icon(module_name)` —
  `odoo-modules` is not a dependency of this crate (the ported function exists
  in `crates/core/odoo-modules/src/module.rs`, unit modules-loading). The seam
  (`kpi_icon_for_module` in kpi.rs) handles the two in-tree branches exactly
  (the `OVERRIDDEN_ICON_BY_MODULE` override and the default icon) and only the
  `get_module_icon` lookup is the `todo!()` — in-tree data hits it for the
  `mail` KPI icon (the `base` KPI takes the override).
- The token branch of `_compute_tips`' rendering is not testable without
  PostgreSQL (the `exists()`/search paths); it is ported, only untested.

## Dropped (no Rust equivalent needed)
- `from zoneinfo import ZoneInfo` — the `start_datetime.replace(tzinfo=...)
  of `_compute_timeframes` is a no-op for the `relativedelta` arithmetic that
  is the only use of the value; the port carries the naive UTC datetime (the
  `company.tz` read is kept for fidelity).
- The `Markup(...)` wrapper of `_compute_preferences` — the ported strings are
  plain `Value::Str`s (the template inserts them verbatim, like Python
  inserts a `Markup` without escaping).
- The `MailDeliveryException` import — the port's mail.mail send path raises
  the delivery failure as an internal error with no distinguishable type (see
  Deviations).

## Deviations from the Python behaviour
- `_cron_send_digest_email` catches EVERY error of `digest.action_send()` and
  logs the Python warning message instead of propagating, because the port
  cannot recognise a `MailDeliveryException` (the mail unit raises it as an
  `OdooError::internal`); Python only catches the delivery exception.
- `_get_kpi_compute_parameters` returns `(start, end, companies_ids)` with the
  companies as an id list (a `Records` cannot cross the `Value` boundary,
  contract §14); `_calculate_kpi` reads the ids only, so the in-crate flow is
  unchanged. An external override of `_get_kpi_compute_parameters` must keep
  returning the ids list in the port.
- `module_by_digest_field` of `_compute_kpis` knows only the
  `kpi_settings_module` override table — the port's `FieldDef` carries no
  defining-module attribute, so a custom boolean KPI field of another module
  (without an override entry) gets the default icon instead of its module's.
- `tip_description = fields.Html(..., translate=html_translate, ...)` is
  declared with `translate(true)`: `TranslateSpec` has no translation-callback
  slot (the field stays translatable; `html_translate` is the term-extraction
  callback of the i18n export).
- `_check_daily_logs` falls through to `today` for an unknown periodicity
  (Python would keep the previous digest's `limit_dt`; all four selection
  values are covered, so it is unreachable through the field).
- Recordset arguments cross the dynamic calls as ids (`_action_subscribe_users`,
  `_action_unsubscribe_users`, `_action_send_to_user`, `_compute_kpis`,
  `_compute_tips`, `_compute_preferences`, the `currency_id` of
  `_format_currency_amount`), per contract §14.

## Dependencies added
- none. The unit compiles with the crate's existing dependencies (`chrono`,
  `odoo-tools`, `odoo-http` for the `url_encode` of the unsubscribe query,
  `odoo-orm`). NOTE: `log` is NOT a dependency of this crate — the two
  `_logger.warning` sites go through `odoo::logging::Logger::new(LOGGER_NAME)`
  (the web-ctl-database convention).

## For the integrator
- Fill `kpi_icon_for_module` in kpi.rs with
  `odoo_modules::module::get_module_icon` once the digest crate may depend on
  odoo-modules (or re-export the function from odoo-tools).
- `digest.py:305`'s set-difference warning keeps insertion order (the Python
  set order is arbitrary) — deterministic output on purpose.
- The logger name constant is `odoo.addons.digest.models.digest`
  (`digest_digest::LOGGER_NAME`); if the crate gains a `log` dependency, swap
  the two `odoo::logging::Logger` call sites for `log::warn!`.
- Cross-unit runtime dependencies, all through dynamic `recs.call(...)`:
  `mail.render.mixin._render_template` (`{record_id: body}` object keyed by
  decimal id strings) and `._render_encapsulate` (render-mixin unit),
  `mail.mail.create`/`send` (mail_mail unit), `res.users._is_internal`/
  `has_group`/`all_group_ids` (res_users unit), `res.users.log` (res_users
  log model of the base addon), `ir.model.fields._get` (base-ir-model-fields
  unit, must return the record or ids), `ir.config_parameter.get_bool/get_int/
  get_str` (base-ir-model-data unit), `env.ref('mail.mt_comment')` /
  `'base.menu_administration'` / `'mail.menu_root_discuss'` / `'base.group_user'`
  / `'base.user_root'` (data files), and `res.company.currency_id` /
  `digest.digest.company_id` navigation.
- The `TranslateSpec::Callable` slot of `tip_description` should carry
  `html_translate` once the i18n unit ports it (currently `true`).

## Integration pass (digest-integration, 2026-12-25)
- The crate compiled and tested as a whole: `u.cmd digest-integration check`
  then `u.cmd digest-integration test` (19 passed, 0 failed). This unit's
  files carry the module tree and `defs()` in the Python file order as the
  real crate expects.
- Two integration-pass cleanups touched this unit's files (the flat unit
  layout's leftovers, all four `dead_code` warnings of the first integrated
  build): the never-called per-file aggregators
  `digest_tip::defs()` / `res_config_settings::defs()` / `res_users::defs()`
  were deleted (the entry `models/digest.rs::defs()` constructs the
  recordset inline; the tests read the entry), and the never-used helper
  `digest_digest::into_value` was removed (its siblings
  `ret_value`/`ret_records`/`rec_ids_value`/… stay and are the shared
  owners). The now-unused `use std::sync::Arc;` went with them.
- `kpi_icon_for_module` (kpi.rs) stays `todo!()`: `get_module_icon` exists
  in odoo-modules, but `odoo-modules` is not a dependency of the digest
  crate — the lead adds the line (see digest-integration.md).
