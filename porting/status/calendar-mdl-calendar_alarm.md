# calendar-mdl-calendar_alarm
- Crate: odoo_addon_calendar (`crates/addons/calendar/src/models/calendar_alarm.rs` +
  `calendar_alarm/` submodule directory)
- Source: addons/calendar/models/ — calendar_alarm.py (77),
  calendar_alarm_manager.py (267), calendar_attendee.py (242),
  calendar_calendar.py (147)
- Status: complete — every class and method of the four Python files is
  registered with a ported body; one `todo!()` (`_default_access_token`, needs
  the `uuid` crate in the unit build) and two documented gaps (the mixed
  positional/named `SQL(...)` call, the selection-callable `_tz_get`)

## Ported
- calendar_alarm.rs (entry): the `defs()` of the four classes in Python file
  order and the dynamic-call plumbing helpers (`db_id`, `db_ids_of_value`,
  `rec_ids_value`, `ret_value` / `ret_records` / `ret_object`, `py_f64`).
- calendar_alarm/alarm.rs: `CalendarAlarm` (`calendar.alarm`) — the 8 fields
  (the `_interval_selection` class attribute as an associated const feeding the
  `interval` selection, `duration_minutes` stored + `search=`,
  `mail_template_id` with its compute/store/readonly=false) and the 4 methods:
  `_compute_duration_minutes` (the minutes/hours/days scaling),
  `_compute_mail_template_id` (the `_xmlid_to_res_id` default and the reset
  branches), `_search_duration_minutes` (the `'in'` recursion through the
  method chain with `Domain::or_all`, the falsy `'='` leaf, the `>=/<=/</>`
  three-way `|`/`&` list and `NotImplementedError` for the other operators),
  `_onchange_duration_interval` (the notify_responsible reset, the interval
  label lookup, the `_description_selection` label of alarm_type and the
  `"%s - %s %s"` name).
- calendar_alarm/alarm_manager.rs: `CalendarAlarm_Manager`
  (`calendar.alarm_manager`, AbstractModel) — the 9 methods; the SQL keeps its
  Python text (`odoo_tools::sql::SQL` terms spliced as `SqlArg::Sql` /
  parameters as `SqlArg::Value`, executed through `cr.execute(sql_tuple)`):
  `_get_next_potential_limit_alarm` (the flush walk, the calcul_delta CTE, the
  partner IN-join branch, the COALESCE/`%(now)s` bound or the now+seconds
  bound, the `_filtered_access('read')` filter — the result dict keyed by the
  decimal event id), `do_check_alarm_for_one_date` (the timedelta windows, the
  alarm-type filter, the `after` from_string guard, the notify_at alerts),
  `_get_notify_alert_extra_conditions` (the empty-SQL hook, returned as
  rendered text), `_get_events_by_alarm_to_notify` (the `lastcall` context
  default of last-week, the extra-condition splice, the events-by-alarm dict),
  `_send_reminder` (the force_send limit, the first-seen event id dedup, the
  two attendee filters, the per-alarm `_notify_attendees` with the rendered
  completion message, `_setup_event_recurrent_alarms`), `get_next_notif` (the
  24h window, the per-event `do_check_alarm_for_one_date` +
  `do_notif_reminder` walk), `do_notif_reminder` (the Python
  `delta.seconds + delta.days * 3600 * 24` arithmetic, the notification dict
  with `_format_notification_message`), `_notify_next_alarm` (the tuple IN
  search, `with_user` + `allowed_company_ids` + `_bus_send`),
  `_format_notification_message` (the context_timestamp/date_context_today
  comparison, `get_formatted_date_and_time` pairs, the four schedule shapes,
  the Markup fragment as a plain string).
- calendar_alarm/attendee.rs: `CalendarAttendee` (`calendar.attendee`) — the
  11 fields (the `_tz_get` selection callable registered as a model method
  delegating to `res.partner._tz_get`, the `STATE_SELECTION` const) and the 15
  methods: `_compute_common_name`, `_compute_mail_tz`, `_tz_get`,
  `create` (the accepted-state default for the current user's partner, the
  email-from-common_name extraction, the base create with the mutated values,
  `event_id.check_access('write')`), `write`, `unlink`
  (`_unsubscribe_partner` first), `copy` (UserError), `_unsubscribe_partner`
  (the attendee/partner intersections + `message_unsubscribe`),
  `_mail_template_default_values`, `_message_add_default_recipients` (the
  id-keyed dict), `_send_invitation_emails` (the start>now filter +
  `env.ref(..., raise_if_not_found=False)`), `_notify_attendees` (the full
  flow: the force_send limit, the `_skip_send_mail_status_update` exclusions,
  the block_mail/no_mail_to_attendees early returns, the `_get_ics_file` map,
  the attachment copies with `split_every`, the ICS attachment creation with
  `clean_context`, the three `_render_field` lookups, the sudo
  `message_notify`, the batched `send_after_commit` +
  `_message_log_batch`), `do_tentative` / `do_accept` / `do_decline` (the
  message_post + state writes).
- calendar_alarm/calendar_calendar.rs: `CalendarCalendar` (`calendar.calendar`)
  — the 11 fields (the command-list default of calendar_user_ids, the
  ir.config_parameter default of calendar_default_privacy, the
  `DomainSpec::Expr` domain of share_user_ids) and the 14 methods:
  `_get_default_calendar_user_values`, `_default_calendar_user_ids` (the
  `Command.create` triple), `_default_calendar_default_privacy`, `write` (the
  two AccessError guards with `_get_public_writable_fields`),
  `_compute_calendar_user`, `_search_calendar_user_id` (the `_search` token
  crossing the domain), `_compute_share_user_ids`, `_inverse_share_user_ids`
  (the diff unlink/create), `_compute_display_name` (the owner branch),
  `_compute_owner_id` (the grouped search, the `dict.get(default)` shape),
  `_unlink_except_primary`, `add_filter_to_list`, `unlink` (the
  active_test=False searches + `_before_calendar_cascade_unlink`),
  `_get_public_writable_fields` (empty).
- Tests (14, all passing): the entry defs order/abstract flags; the alarm
  compute table, the four `_search_duration_minutes` domain shapes (including
  the `'in'` flattened OR and the `NotImplementedError`), the onchange name
  builds; the alarm manager `do_check_alarm_for_one_date` alert windows,
  `do_notif_reminder` dict, `_get_notify_alert_extra_conditions`; the attendee
  `_mail_template_default_values` / `_message_add_default_recipients` shapes,
  the copy UserError and the do_accept state/message flow (mock
  message_post); the calendar calendar `write` guards (privacy rejection for
  a non-owner in a non-su environment, the su skip), `_unlink_except_primary`,
  `add_filter_to_list` toggle and `_get_public_writable_fields`.

## Not ported (todo!() in code)
- `CalendarAttendee._default_access_token` (calendar_attendee.py:22) —
  `uuid.uuid4().hex` needs the `uuid` crate, which the calendar crate's
  Cargo.toml already declares but the regenerated unit build does not carry
  yet. The `access_token` field keeps `.default("_default_access_token")` and
  the method is registered; replace the body with
  `Value::from(uuid::Uuid::new_v4().simple().to_string())` once `uuid` is in
  the unit build (Python `.hex` is the 32 simple hex digits).

## Dropped (no Rust equivalent needed)
- `import uuid` / `import logging` (the todo above; the `_logger.warning` uses
  `odoo::logging::Logger::new` like the other units) and the `markupsafe
  Markup` import (the notification fragment crosses as a plain pre-rendered
  string).
- The `:param notif:` / `:param mail:` doc lines of
  `do_check_alarm_for_one_date` — stale Python docs for removed parameters.

## Deviations from the Python behaviour
- `SQL("(%(now)s + interval %s second )", seconds, now=...)`
  (calendar_alarm_manager.py:63) mixes positional and named arguments, which
  Python's `LiteralSQL.__init__` refuses with TypeError; the port keeps the
  evident intent (splicing in appearance order: now first, seconds second).
- `_get_notify_alert_extra_conditions` returns the rendered SQL *text* instead
  of an `SQL` object (an `SQL` cannot cross a dynamic call); the caller splices
  it back as an SQL term.
- `_get_next_potential_limit_alarm` returns a dict keyed by the decimal event
  id string (Python keys by the int id); `_get_events_by_alarm_to_notify` and
  `_message_add_default_recipients` do the same for their id-keyed dicts.
- `_send_reminder` dedups the event ids keeping the first-seen order (Python
  uses a `set`, whose iteration order is arbitrary).
- `_get_notify_alert_extra_conditions` / `do_check_alarm_for_one_date` /
  `_format_notification_message` / `_notify_attendees` translate through the
  port's data-driven translations: the `_('...')` texts stay English.
- `_notify_attendees` logs through `odoo::logging::Logger::new` (the port's
  `_logger` equivalent).
- The fixture of the calendar tests strips `translate` from `calendar.alarm.name`
  and stubs `res.users._get_group_ids` / `ir.access._get_all_access` /
  `_make_model_access_error` (the access machinery needs the full ir.access
  port); the assertions target this unit's logic only.

## Dependencies added
- none (the `uuid` note above: already in `crates/addons/calendar/Cargo.toml`,
  missing from the regenerated unit build only).

## For the integrator
- Fill `CalendarAttendee._default_access_token` with
  `uuid::Uuid::new_v4().simple().to_string()` once the unit build carries
  `uuid` (regenerate the unit crate or integrate the crate).
- Dynamic-call targets this unit relies on at runtime (all through
  `recs.call(...)`, nothing to rewrite): `calendar.event` methods
  (`_filtered_access`, `_setup_event_recurrent_alarms`,
  `_skip_send_mail_status_update`, `_get_ics_file`,
  `_before_calendar_cascade_unlink`, `get_formatted_date_and_time`,
  `message_post`, `message_notify`, `check_access`, `unlink`,
  `_message_log_batch`) — unit calendar-mdl-calendar_event*; `calendar.user`
  / `calendar.recurrence` (their own units); mail side: `mail.template
  ._render_field`, `mail.message` browse, `mail.mail.mail_ids
  .send_after_commit`, `mail.thread.message_notify`, `message_unsubscribe`,
  `message_post`; base side: `ir.model.data._xmlid_to_res_id`,
  `ir.config_parameter.get_int/get_bool/get_str`, `ir.attachment.create/
  copy_data`, `res.partner._tz_get`, `res.users._bus_send`,
  `env.ref('calendar.calendar_template_meeting_invitation')`.
