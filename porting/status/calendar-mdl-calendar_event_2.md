# calendar-mdl-calendar_event_2
- Crate: odoo_addon_calendar (`crates/addons/calendar/src/models/calendar_event_2.rs` + `calendar_event_2/` submodule directory)
- Source: addons/calendar/models/calendar_event.py L96-1597 — the methods of
  `calendar.event` whose `def` lies between `_onchange_allday` (L339, the
  first `def` after the field definitions) and `_skip_send_mail_status_update`
  (L1595). The class head, the fields and the first `@api.model` methods
  (`get_state_selections`, `default_get`, `_default_partners`, `_default_start`,
  `_default_stop`, `_get_model_selection`) belong to unit
  calendar-mdl-calendar_event; everything from `_track_log_get_default_subtype`
  (L1599) belongs to calendar-mdl-calendar_event_3.
- Status: complete — all 75 methods of the line range are registered with
  ported bodies; the two `todo!()` seams are the `uuid.uuid4()` calls (missing
  dependency) and the `_fetch_query` ORM gap.

## Ported
- calendar_event_2.rs: the pure-extension `ModelDef`
  (`ModelMeta::extending(&["calendar.event"])`, no fields) registering the 75
  methods in Python file order with their decorators (`@api.model` on
  `_set_videocall_location` / `get_discuss_videocall_location` /
  `_read_group` / `_read_grouping_sets`, `@api.model_create_multi` on `create`,
  the `@api.onchange` / `@api.constrains` / `@api.depends` /
  `@api.depends_context` metadata).
- calendar_event_2/shared.rs: the `Value`-boundary plumbing
  (`db_id`, `rec_ids_value`, `ids_of_value`, `opt_id_of_value`, `ret_value`
  with recordsets crossing as ids, `ret_records`, `update_values`,
  `domain_value`, `origin_db_id`), the `DISCUSS_ROUTE` class-attribute copy,
  Python `round` (half to even), the `TIME_REGEX` scanner of calendar_event.py:57-77
  (the Python lookahead becomes a post-filter: a bare-hour match without an
  end group is discarded and the scan resumes one character later — verified
  equivalent against the Python semantics on the suite shapes), the babel
  `parse_time` stand-in for the regex-guaranteed shapes, the
  `context_or_user_tz_name` helper, the werkzeug url stand-ins
  (`ParsedUrl::parse/with_scheme_and_netloc/to_url`, `url_encode` sorted with
  `quote_plus`), and the local copies of `intervals_overlap`
  (tools/intervals.py:163) and `interval_from_events`
  (calendar/models/utils.py, the `Intervals.__init__` normalization with
  adjacent-interval merging).
- calendar_event_2/computes.rs (:338-541): `_onchange_allday`,
  `_compute_calendar_id`, `_get_calendar_id_domain`,
  `_compute_calendar_is_displayed`, `_compute_should_show_status`,
  `_compute_current_attendee`, `_search_current_attendee`, `_compute_alarm_ids`
  (the `_origin` default-alarm guard via `Records::origin`),
  `_compute_attendees_count`, `_compute_user_can_edit` (the editor-candidates
  set as an insertion-ordered id set: calendar owner / writable calendar /
  attendees' users / organizer / creator / `_origin` attendees' users /
  group_system administrators), `_compute_invalid_email_partner_ids`
  (`odoo_tools::mail::single_email_re_is_match`), `_compute_effective_privacy`
  (the privacy → sudo calendar default → user primary calendar → 'public'
  chain), `_search_effective_privacy` (the four-branch OR domain),
  `_compute_privacy_placeholder` (`fields_selection::selection_description_selection`),
  `_compute_is_highlighted`, `_compute_is_organizer_alone`,
  `_compute_display_time`, `_compute_dates`, `_compute_duration` (dynamic
  `_get_duration`), `_compute_res_record`, `_inverse_res_record`
  (`fields_reference::reference_parse` + `ir.model._get_id`).
- calendar_event_2/schedule.rs (:543-811): `_compute_stop` (the
  `remove_to_compute` of duration, the minute rounding with Python's
  half-to-even `round`, the allday −1 s), `_onchange_date`, `_inverse_dates`
  (the 8:00/18:00 allday convention with the start/stop ↔ start_date/stop_date
  branch), `_check_closing_date` (both ValidationErrors with the Python
  message text), `_check_organizer_validation_conditions`,
  `_compute_rrule_type_ui`, `_compute_recurrence` (the full merge
  `{**false_values, **defaults, **event_values, **rrule_values}` with the
  `current_rrule` / `default_rrule_values` / `rrule_type` fallback chain),
  `_compute_display_description` (`is_html_empty`),
  `_compute_google_calendar_url` (the datetime/date formats and the sorted
  url_encode), `_compute_unavailable_partner_ids` (the merged
  `interval_from_events` stretches, the busy-map get with `_origin` ids and
  the `|=` union), `_compute_videocall_location`, `_calendar_event_ensure_token`,
  `_is_partner_unavailable` (`intervals_overlap`), `_set_videocall_location`,
  `_compute_videocall_source`, `_set_discuss_videocall_location`,
  `get_discuss_videocall_location`, `_onchange_name_extract_time`,
  `_parse_time_from_title` (the full 9-5/overnight logic with the
  `context tz or user tz` timezone and the DST fold=0 conventions).
- calendar_event_2/crud.rs (:813-1349): `create` (the defaults merge, the
  meeting-activity attachment loop with the `orig_activity_ids` branch, the
  `_set_videocall_location` pass, the `_attendees_values` fill, the
  contact-description enrichment with the per-vals attendee partner scan and
  the `<div>` wrap, the recurring/other split with the two `super().create`
  calls, the per-event `_apply_recurrence_values` pass, the
  `_send_invitation_emails` / `_ensure_videocall_channels` calls, the
  `_sync_activities` heuristic on non-create commands and the alarm setup
  split by `filtered('recurrence_id')`), `_compute_field_value` (the
  `compute_sudo` → `with_context(prefetch_fields=False)` super dispatch),
  `_fetch_query` (todo, see Not ported), `write` (the full flow: the
  `recurrence_update` pop, the `break_recurrence` exact-False test, the
  recurrent-fields UserError guard, the videocall-channel-only shortcut, the
  `_set_videocall_location` pass, the partner-commands → attendees +
  `_add_members` diff, the time/alarm flags, the `follow_recurrence` reset,
  the recurrence_values/time_values pops, the
  `_break_recurrence` / `_rewrite_recurrence` / `_update_future_events`
  dispatch, the reapply block, the detach/archive split, the
  `_setup_alarms` notifications, the needsAction attendee reset, the
  `_get_new_invited_attendees` invitation and the changedate template
  notification for future starts, the videocall ensure/sync and the
  base-event re-selection on archive), `_check_private_event_conditions`,
  `_compute_display_name` (the hidden subset → 'Busy' +
  super on the rest), `_read_group` / `_read_grouping_sets` (the fnames scan
  and the `_get_default_privacy_domain` AND for non-public fields when not
  su), `unlink` (the alarm-filtered attendees, the base-event recurrence
  search after the super unlink, the orphan videocall channels and the
  `_notify_next_alarm`), `_unlink_with_sync_and_recurrence_check`, `copy`
  (the clear commands and the partner re-write per copy),
  `action_confirm`, `action_open_archive_or_unlink_wizard` (both the multi
  and the single wizard dicts), `_mail_get_operation_for_mail_message_operation`
  (the prepended `((domain_private, 'write'), ...)` entry with the optimized
  not-attending domain), `_attendees_values` (the command translation core in
  `attendee_partner_moves`, the attendee unlink search and the create
  commands), `_filtered_persistent`.
- calendar_event_2/videocall.rs (:1357-1493): `_ensure_videocall_channels`
  (the flush first, the five skip conditions), `_sync_videocall_channels`
  (the sudo channels, the first meeting of each), `_get_videocall_channel_description`,
  `_create_videocall_channel` (the recurrence channel reuse search),
  `_create_videocall_channel_id` (`discuss.channel._create_group` with the
  `video_full_screen` display mode and the propagation to the recurrence),
  `_get_today_domain` (the discuss bounds), `_get_default_privacy_domain`
  (the polish-notation calendar and event domains with the `calendar.calendar._search`
  query token leaf and the internal-user extensions), `_is_event_over`,
  `_before_calendar_cascade_unlink`.
- calendar_event_2/actions.rs (:1495-1597): `set_discuss_videocall_location` /
  `clear_videocall_location` (the frontend stubs returning True),
  `action_open_calendar_event`, `action_sendmail` (the user-email guard and
  the invitation template), `action_open_composer` (the no-attendees
  UserError, the `_xmlid_to_res_id` template and the compose context),
  `action_join_video_call`, `action_join_meeting` (the membership test and
  the link command), `action_mass_deletion` (the three settings),
  `action_mass_archive` (the `_get_archive_values` writes, the `_stop_at`
  future branch and the self_only base-event re-selection),
  `_skip_send_mail_status_update`.
- Tests (33, all passing): the registration metadata (75 names in Python
  order + decorators); the shared pure helpers (py_round half-to-even, the
  TIME_REGEX scanner incl. the bare-hour lookahead filter, babel parse_time
  shapes, url_encode sorting/quoting, the ParsedUrl roundtrip,
  intervals_overlap touching intervals, the interval merging on a fixture);
  `_compute_duration` through the dynamic `_get_duration` (1.5 / −1.0 and the
  recorded call args), `_compute_stop` (minute rounding, falsy duration 1.0 h,
  allday −1 s, falsy start), `_compute_dates`, `_check_closing_date` (both
  error messages), `_inverse_dates` (the 8:00/18:00 write and the single-date
  dates write), `_compute_rrule_type_ui` (interval 1 / ≠1 / defaults / off),
  `_compute_display_description`, `_compute_videocall_source`,
  `_compute_res_record` + `_inverse_res_record`, `_parse_time_from_title`
  (9-5 am-to-pm, the Europe/Brussels shift, the overnight range, no match),
  `_attendees_values` (set/link/plain-ids/empty-self with the recorded
  searches), `_compute_attendees_count`, `_compute_current_attendee`, the
  write videocall-channel shortcut, the write time-field
  follow_recurrence/setup-alarms flow, `_check_private_event_conditions`
  (public/confidential/organizer/attendee/members_only branches),
  `_get_calendar_id_domain` + `_get_today_domain`,
  `_search_effective_privacy` ('in' domain and the unsupported-operator
  internal error), `_is_event_over`, `action_confirm` +
  `_skip_send_mail_status_update` + the frontend stubs,
  `action_open_composer`, `action_join_meeting` + `action_join_video_call`,
  `action_mass_deletion` self_only unlink, `_onchange_allday`,
  `_onchange_name_extract_time` (the quick-create gate).

## Not ported (todo!() in code)
- `_fetch_query` — the port's ORM invokes the inherent
  `Records::_fetch_query` and never dispatches `_fetch_query` overrides
  through the method chain, and the `Query`/`FieldDef` arguments cannot
  travel through a dynamic `call` (calendar_event.py:982). The registered
  method keeps the Python signature and todos; the private-field masking
  (`_check_private_event_conditions` → 'Busy' replacement of `name`,
  `description`, ...) needs an ORM hook for addon-side masking of fetched
  records.
- `_calendar_event_ensure_token` — the token-creation branch
  (`self.sudo().write({'access_token': str(uuid.uuid4())})`,
  calendar_event.py:716) needs the `uuid` crate, which is not a dependency of
  the calendar addon crate; the existing-token path is ported.
- `get_discuss_videocall_location` — `uuid.uuid4().hex`
  (calendar_event.py:758); same missing `uuid` dependency.

## Dropped (no Rust equivalent needed)
- `if typing.TYPE_CHECKING`-style imports and the `vobject` import guard of
  the module header (unit calendar-mdl-calendar_event; `vobject` is only used
  by `_get_ics_file`, unit 3).
- `with_prefetch(organizer_ids)` / `with_prefetch(partner_ids)` of `create`
  — the port's recordsets have no prefetch hint (browsing the id sets keeps
  the same read results, only the batching hint is gone).
- The Python set iteration order of `_attendees_values` and the write
  partner diff — the port keeps insertion order (see Deviations).

## Deviations from the Python behaviour
- `_set_videocall_location(vals_list)` mutates the dicts of the list in place
  in Python; a mutation cannot cross the dynamic `call`, so the port's method
  *returns* the (possibly updated) `vals_list` and the two in-tree callers
  (`create`, `write`) re-take the returned list. Other units' callers
  (google_calendar / microsoft_calendar sync) should adopt the returned list.
- `_search_effective_privacy` returns `NotImplemented` in Python for
  operators other than `in` / `not in` (which fails later in the caller); the
  port raises the equivalent `OdooError::internal` immediately.
- Sets whose iteration order Python leaves arbitrary (the removed/added
  partner ids of `_attendees_values`, the `editor_candidates` of
  `_compute_user_can_edit`, the unavailable-partner union) keep insertion
  order in the port, so the produced command lists are deterministic.
- The babel `parse_time(start_raw, locale=locale)` of
  `_parse_time_from_title` is a shape-based parse of the forms the
  `TIME_REGEX` lets through (`H`, `H:MM`, `H:MM? am/pm/a.m./p.m.`, with
  `h`/`hr` read as a 24h hour like the `HH'h'mm` locales); the babel locale
  patterns themselves are not modelled, so an exotic locale could parse a
  shape differently. Unparseable input raises the internal error Python's
  `ValueError` becomes.
- A wall time inside a DST gap in `_parse_time_from_title` maps through the
  offset one hour earlier (an approximation of Python's `fold=0` pre-transition
  offset); ambiguous (fall-back) times take the earliest offset, exactly
  Python's `fold=0`.
- `_inverse_res_record` reads the `res_record` Reference value as its port
  format (the `"model,id"` string, fields_reference.rs) instead of a
  recordset: `res_record._name` / `.id` are the two halves of `reference_parse`.
- `m2o`/x2many "cleared" values read back as `Value::Null` in the port's
  cache where Python reads `False` (the port's cache format); the truthiness
  semantics are identical.
- `RRULE_TYPE_SELECTION_UI` and the `TIME_REGEX` pieces are local copies of
  the module constants defined in the L1-93 range (unit
  calendar-mdl-calendar_event), like `DISCUSS_ROUTE` is a local copy of the
  class attribute — see For the integrator.

## Dependencies added
- none. The unit compiles with the crate's existing dependencies (`odoo`,
  `odoo-tools`, `odoo-orm`, `chrono`, `regex`, `serde_json`).
- **Missing dependency (blocked, needs the integrator):** `uuid = { workspace = true }`
  in `crates/addons/calendar/Cargo.toml` for the two `uuid.uuid4()` seams
  above (the workspace already carries `uuid = { version = "1", features = ["v4", "v1"] }`).
  `chrono-tz` is also *not* a direct dependency of the addon crate — the port
  works around it by resolving timezone names through the public
  `odoo_tools::_monkeypatches::zoneinfo::resolve_timezone` and never naming
  the `chrono_tz::Tz` type; if the integrator prefers, adding
  `chrono-tz = { workspace = true }` would let `_parse_time_from_title` be
  written directly.

## For the integrator
- Fill the two `uuid.uuid4()` todos in `schedule.rs`
  (`_calendar_event_ensure_token`, `get_discuss_videocall_location`) once
  `uuid` is a dependency of the addon crate; the surrounding code (the
  sudo write of `access_token`, the `{base}/{DISCUSS_ROUTE}/{token}` shapes)
  is already in place.
- `_fetch_query` (calendar_event.py:982) needs an ORM-side hook: the
  recompute/fetch engines call the inherent `Records::_fetch_query` /
  `Records::_compute_field_value` and bypass addon overrides registered in
  the chain. `_compute_field_value` is ported at the registered level (it
  dispatches `compute_sudo` correctly when reached); `_fetch_query`'s body is
  a todo until the ORM grows the hook.
- Local copies to point at the owning units after the merge:
  `shared::DISCUSS_ROUTE` → the class attribute of the
  calendar-mdl-calendar_event unit; `shared::TIME_REGEX` and the
  `HOUR`/`MINUTES`/`SUFFIX`/`RANGE_DELIM` constants → the module constants of
  the same unit (this port's scanner is the lookahead-free equivalent, keep
  whichever form the merged module standardizes on); `shared::intervals_overlap`
  / `intervals_from_events` → the `odoo/tools/intervals.py` and
  `calendar/models/utils.py` ports (unit calendar-mdl-calendar_event_type).
- Dynamic-call targets this unit relies on at runtime (all already through
  `recs.call(...)`, nothing to rewrite): `res.users._find_or_create_primary_calendar`,
  `_has_any_active_synchronization`, `_is_internal`, `has_group`
  (calendar res.users unit); `calendar.recurrence.default_get`,
  `_apply_recurrence_values`, `_break_recurrence`, `_rewrite_recurrence`,
  `_update_future_events`, `_setup_alarms`, `_select_new_base_event`,
  `_stop_at`, `_get_first_event` (calendar_recurrence unit — its
  `_get_recurrent_fields` must cross as an array of field-name strings);
  `calendar.attendee._send_invitation_emails`, `search`
  (calendar_attendee unit); `calendar.alarm_manager._notify_next_alarm`;
  `res.partner._get_busy_calendar_events` (the calendar res.partner unit —
  its `{partner_id: recordset}` result must cross as an object keyed by the
  decimal id string with recordsets as ids);
  `calendar.event._get_duration`, `_get_display_time`,
  `_get_recurrent_fields`, `_get_time_fields`, `_get_public_fields`,
  `_get_activity_excluded_models`, `_get_activity_deadline_from_start`,
  `_get_contact_details_description`, `_get_new_invited_attendees`,
  `_sync_activities`, `_get_customer_summary`, `_get_customer_description`,
  `_get_archive_values`, `_get_recurrence_params`,
  `_track_log_get_default_subtype` (unit calendar-mdl-calendar_event_3 —
  sets cross as arrays of strings, recordsets as ids);
  `mail.activity.type` / `mail.activity` searches and reads, `_notify_attendees`
  (mail units); `ir.model._get_id`, `ir.model.data._xmlid_to_res_id` (base);
  `discuss.channel._create_group`, `_get_today_bounds`,
  `channel_change_description`, `_add_members` (discuss units);
  `get_record_default_action` on arbitrary `res_model` targets;
  `ir.config_parameter.get_str` (through the base `get_base_url`).
- The returned-vals-list convention of `_set_videocall_location`: the sync
  modules that call it (google_calendar / microsoft_calendar) must use the
  returned list, since their Python relied on in-place mutation.
