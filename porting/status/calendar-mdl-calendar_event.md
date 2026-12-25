# calendar-mdl-calendar_event
- Crate: odoo_addon_calendar (`crates/addons/calendar/src/models/calendar_event.rs`)
- Source: addons/calendar/models/calendar_event.py L1-95 — the module
  constants and `get_weekday_occurence` — plus the class head of
  `calendar.event` (L96-104), the six `@api.model` methods that sit before the
  field definitions (L106-166), the full field table (L169-336) and the two
  SQL constraints (L328-336). The methods with a `def` in L338-1597 are unit
  calendar-mdl-calendar_event_2, the rest of the file (L1599-end) is unit
  calendar-mdl-calendar_event_3.
- Status: complete — the defining `ModelDef` of `calendar.event` with every
  field of the Python table; no `todo!()`.

## Ported
- The module surface of L1-95: `SORT_ALIASES`, `RRULE_TYPE_SELECTION_UI`, the
  `TIME_REGEX` pieces (`HOUR`, `MINUTES`, `SUFFIX`, `RANGE_DELIM` and the
  assembled case-insensitive pattern) and `get_weekday_occurence` with its
  doctest.
- The defining `ModelDef` of `calendar.event`: `_name` / `_description`
  ("Calendar Event") / `_order` ("start desc") /
  `_inherit = ["mail.thread", "mail.activity.mixin"]`, the SQL constraints
  `_access_token_unique` (`unique(access_token)`) and
  `_check_no_recurrent_draft` (`CHECK(NOT (is_draft AND recurrency))`), and
  the 76-field table in Python order — `name`, `calendar_id` (compute, store,
  btree index, cascade ondelete, the `domain=lambda self:` callable bridging
  to `_get_calendar_id_domain`), `calendar_color` / `partner_id` / `res_model`
  / `res_model_name` / `current_status` related fields, `user_id`
  (btree_not_null, the `default=lambda: env.user` lambda as
  `_default_user_id`), `access_token` (the `str(uuid.uuid4())` default as
  `_default_access_token`, copy=False), `start` / `stop` (the
  `_default_start` / `_default_stop` defaults, `_compute_stop`, store +
  readonly=False), `start_date` / `stop_date` (compute `_compute_dates` +
  inverse `_inverse_dates`), `res_id` (`Many2oneReference` with
  `model_field='res_model'`), `res_record` (`Reference` with the
  `_get_model_selection` method selection), the x2many fields
  (`meeting_activity_ids`, `attendee_ids`, `categ_ids`,
  `partner_ids` with the derived `calendar_event_res_partner_rel` columns,
  `alarm_ids` with the derived columns and `ondelete='restrict'`, the two
  computed non-stored m2m without relation), and the full recurrence block
  (`rrule`, `rrule_type_ui` from `RRULE_TYPE_SELECTION_UI`, `rrule_type` /
  `event_tz` / `end_type` / `interval` / `count` / `mon`..`sun` / `month_by`
  / `day` / `weekday` / `byday` / `until` on `_compute_recurrence`,
  `recurrence_id`, `recurrency`, `follow_recurrence`, `recurrence_update`)
  and the UI-count fields.
- The methods of the class head:
  `get_state_selections` (the `CalendarAttendee.STATE_SELECTION` data),
  `default_get` (the `default_res_model`/`default_res_model_id` context
  enrichment through `ir.model._get_id` and the browsed sudo `ir.model`, the
  super call on the enriched context, the active_model/active_id fallback and
  the `is_draft` → `show_as='free'` default), `_default_partners` (the
  current user's partner plus an uninvited `res.partner` active_id),
  `_default_start` (the `now + (datetime.min - now) % timedelta(minutes=30)`
  rounding, factored into the pure `default_start_at`), `_default_stop`
  (start + `self.get_default_duration()` hours, dynamic call),
  `_default_user_id` / `_default_access_token` (the two default lambdas),
  `_tz_get` (the selection callable imported from
  `base/models/res_partner.py`, rebuilt from
  `odoo_tools::date_utils::all_timezones` with the `Etc/*`-last sort key) and
  `_get_model_selection` (the `ir.model` search of the
  `res_record` reference selection).
- Tests (12, all passing): the `get_weekday_occurence` doctest (plus the
  month boundaries), the TIME_REGEX shapes with the bare-hour/lookahead
  filter, the `default_start_at` half-hour rounding, the meta (name,
  description, order, inherit, both constraints), the full field-name list in
  Python order with the load-bearing shapes (required/index/related/tracking/
  compute/default/`model_field`/m2m relation+ondelete), the method
  registration (9 names, all `@api.model`), `get_state_selections`,
  `default_get` (the context enrichment and the double `_get_id` call, the
  active_model/active_id fill, the draft → free default), `_default_partners`
  (all four branches), `_default_start` / `_default_stop` (the dynamic
  `get_default_duration` in the missing-attribute case and with a 1-hour fake)
  and `_get_model_selection` + `_tz_get` (the search domain and the sort).

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- `_mail_post_access = 'read'` and `_systray_view = 'calendar'`
  (calendar_event.py:101-102) — `ModelMeta` has no slot for these class
  attributes yet; the `res_users.py:177` consumer of `_systray_view`
  (calendar res.users unit) and the mail posting-access machinery need a
  ModelMeta extension before they can be wired (see For the integrator).
- The Python `import` lines (module machinery) and the `vobject` import guard
  (its only consumer, `_get_ics_file`, is unit calendar-mdl-calendar_event_3).
- The `try/except ImportError` around `vobject` — no Python import machinery.

## Deviations from the Python behaviour
- `TIME_REGEX`: the `regex` crate has no lookaround, so the bare-hour
  lookahead (`HOUR(?=\s*{RANGE_DELIM}\s*{LOOSE_TIME})`) is emulated by the
  consumer: a match whose first group is a bare hour and whose end group is
  empty is discarded and the search resumes one character later (the
  equivalent scanner lives in `calendar_event_2::shared::search_time_in_title`,
  which carries its own copy of the constants until the merge). The
  assembled pattern here matches the ranges through an optional group.
- The selection data the Python file imports from the sibling models at
  import time (`RRULE_TYPE_SELECTION`, `END_TYPE_SELECTION`,
  `MONTH_BY_SELECTION`, `WEEKDAY_SELECTION`, `BYDAY_SELECTION` from
  calendar_recurrence.py, `CalendarAttendee.STATE_SELECTION` from
  calendar_attendee.py) and `_tz_get` are written as their computed values /
  local implementations here; see For the integrator for the merge pointers.
- `partner_ids` and `alarm_ids` declare their many2many relation without
  explicit columns in Python; the port fills the derived
  `calendar_event_id` / `res_partner_id` / `calendar_alarm_id` column names
  (the `'%s_id' % table` rule of fields_relational.py:1338), which is what
  the ORM derives at setup.

## Dependencies added
- none (`uuid` for the `_default_access_token` lambda was already added to
  the crate's Cargo.toml by the integrator; `chrono-tz` is still not a direct
  dependency — `_tz_get` uses `odoo_tools::date_utils::all_timezones`, which
  is chrono-tz-backed but public).

## For the integrator
- Point the local copies at their owning modules after the merge:
  `RRULE_TYPE_SELECTION` / `END_TYPE_SELECTION` / `MONTH_BY_SELECTION` /
  `WEEKDAY_SELECTION` / `BYDAY_SELECTION` → the calendar_recurrence unit;
  `STATE_SELECTION` → the calendar_attendee unit (calendar-mdl-calendar_alarm);
  `_tz_get` → `odoo_addon_base::models::res_partner::_tz_get` (the base port
  exposes it as a free function, res_partner.rs:150 — the crate already
  depends on `odoo_addon_base`, only this unit crate does not);
  `calendar_event_2::shared::{DISCUSS_ROUTE, TIME_REGEX, ...}` → this file.
- `ModelMeta` needs slots for `_mail_post_access` (mail.thread's posting
  access check) and `_systray_view` (read by the calendar `res_users.py:177`
  systray helper) before those behaviours are wired; the Python values here
  are `'read'` and `'calendar'`.
- The dynamic-call targets this unit relies on at runtime (all through
  `recs.call`, nothing to rewrite): `ir.model._get_id` / `search` (base);
  `get_default_duration` (unit calendar-mdl-calendar_event_3);
  `_get_calendar_id_domain` (unit calendar-mdl-calendar_event_2, the
  `calendar_id` domain callable).
