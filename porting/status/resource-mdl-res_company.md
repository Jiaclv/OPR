# resource-mdl-res_company
- Crate: odoo_addon_resource (`crates/addons/resource/src/models/res_company.rs` +
  `res_company/` submodule directory)
- Source: `addons/resource/models/res_company.py` (72), `res_users.py` (14),
  `resource_calendar.py` (1169) — the three files in full
- Status: complete — every class, field and method of the three files is
  ported with a body; no `todo!()` remains. The cross-unit seams are dynamic
  calls (contract §13), listed under "For the integrator".

## Ported
- res_company.rs: the unit entry — the three `ModelDef`s of the Python files
  in file order (`ResCompany`, `ResUsers`, `ResourceCalendar`) and the
  submodule declarations.
- res_company/company.rs: the `res.company` extension —
  `resource_calendar_ids` / `resource_calendar_id` / `tz` (the `Selection(
  _tz_get, ...)` field over a local `_TZS` copy), `_compute_tz` (context tz →
  user tz → UTC, refined to the single timezone of the country through
  `country_timezones()`), `_init_data_resource_calendar` (@api.model),
  `_create_resource_calendar`, `_prepare_resource_calendar_values`,
  `create` (@api.model_create_multi: default calendar for the companies
  without one via `.sudo()`, then the form-view company fix-up),
  `_get_company_tz`, `_get_company_today` (`fields.Date.context_today` on the
  company timezone).
- res_company/users.rs: the `res.users` extension — `resource_ids` and
  `resource_calendar_id` (`related='resource_ids.calendar_id'`,
  `readonly=False`).
- res_company/calendar.rs: the `resource.calendar` head — the 17 fields in
  Python order (the `company_id` `domain=lambda self:` became a
  `DomainSpec::Callable` closure and the lambda default a registered
  `_default_company_id` method), `default_get` (the company-name fallback),
  `copy_data` (the non-fixed calendars keep their user-set rates),
  `_is_flexible` / `_is_fully_flexible` / `_is_duration_based`,
  `_get_attendances_to_unlink`, `_convert_single_occurrence_recurrencies`,
  `_clean_excluded_occurrences`, `_calendar_clean_up`, the nine compute
  methods with their `@api.depends` (`_compute_full_time_required_hours`
  compares the reference against `calendar._origin`), `_compute_work_resources_count`
  (`_read_group` `calendar_id`/`__count`), `_verify_hours`
  (@api.constrains → `OdooError::validation`), `_compute_is_fulltime`
  (`float_compare(..., 3)`), `_compute_work_time_rate`, `is_calendar_referenced`
  (the `ir.model.fields` scan, sudo search_count per field), the
  `create` / `write` overrides (`_get_attendances_to_unlink().unlink()`) and
  `_get_default_attendance_ids` (the company copy through `_to_dict`, else the
  five duration-based 8h days Monday-Friday as `Command.create` values).
- res_company/calendar_intervals.rs: the computation API —
  `_attendance_intervals_batch` (the per-day generation with the
  duration-based contiguity centered on 12:00, the outer bounds over the
  timezones with Python's `replace(tzinfo=UTC)` relabeling, the per-tz clip,
  the flexible/fully-flexible branches behind `_get_calendar_data_at`),
  `_handle_flexible_leave_interval` (whole-day leave bounds),
  `_leave_intervals` / `_leave_intervals_batch` (the leave search with the
  `calendar_id` / `resource_id` / date windows, the company filter of the
  global leaves, the flexible hook, the per-resource `Intervals(
  keep_distinct=True)`), `_work_intervals_batch` (attendance − leave),
  `_unavailable_intervals` / `_unavailable_intervals_batch` (the UTC
  complement, the flexible resources getting only their leaves and no key
  when they have none), `_get_attendance_intervals_days_data` (the per-day
  split at midnight and the 0.5/1-day rule through the pure `days_data_days`
  core), `_get_reference_hours_per_day`, `_get_closest_work_time` (the
  closest boundary by |interval boundary − dt|), `_get_unusual_days` (the
  flexible-resource branch over the leave days, else the work days of the
  calendar-level intervals), `_works_on_date`, `_get_attendances_by_date`
  (the three-part fetch domain, the ad-hoc grouping by `date or dayofweek`,
  the recurrency `_filter_by_date` per day) and `get_attendances` (the RPC
  list with `date` / `other_dates`).
- res_company/calendar_external.rs: the external API —
  `get_work_hours_count` (dates combine at time.min/time.max in the company
  timezone, naive datetimes mean UTC), `get_work_duration_data`
  (`localized` → the aware triples → `_get_attendance_intervals_days_data`),
  `plan_hours` and `plan_days` (the 100 windows of 14 days forwards and
  backwards, the found-day sets in the company timezone, `False` when the
  search range runs out), over the shared `window_intervals` fetch.
- res_company/timezones.rs: the module-level helpers — the `_TZS` selection
  list (all_timezones sorted with the `Etc/*` entries last), `_tz_get`,
  `country_timezones()` (odoo/modules/db.py:279 — zone.tab from
  `PYTHONTZPATH`/the POSIX TZPATHs, `@functools.cache` → `LazyLock`), and the
  IANA-name resolution (`resolve_tz` through `Environment::tz` on a derived
  environment) behind `localize_wall` / `astimezone` / `combine` /
  `add_seconds` / `add_days` with the `fold=0` semantics of Python's aware
  datetimes.
- res_company/intervals.rs: the pure scheduling core — the `IntervalMeta`
  payload (record id or unsaved `duration_hours`) with the `IntervalRecords`
  impl (a newtype `Meta`: the `Vec` itself is foreign, the orphan rule), the
  `CalIntervals` (= `odoo_tools::intervals::Intervals<DateTime<FixedOffset>,
  Meta>`), the aware arithmetic on concrete offsets (`localize`, `combine`,
  `add_seconds`, `hours_between`, `python_days` with Python's floor, the
  `rrule(DAILY)` iterator `daily_range`, `utc_instant`), the aware-value
  convention (`split_aware_value` / `aware_to_value`), the interval/map
  (de)serialization (`intervals_to_value`, `intervals_map_to_value`,
  `intervals_map_get` with the Python KeyError), and the algorithm cores
  `clip_base_result`, `fully_flexible_interval`, `flexible_intervals`,
  `flexible_leave_bounds`, `split_hours_per_day`, `days_data_days`.
- Tests (28, all passing): `intervals_tests.rs` — the arithmetic idioms
  (float_to_time, wall-clock addition, `timedelta.days` flooring, the rrule
  range), the payload and value round-trips, the keep_distinct clipping, the
  flexible allocation (daily targets, the weekly cap, the 7-day blocks, the
  period clamping), the whole-day leave bounds, the midnight splitting and
  the 0.5/1-day rules with the thousandth rounding; `tests.rs` — the class
  registration in Python order, the three field lists with their parameters,
  the 41 method names in `def` order and the decorator flags
  (`@api.model`, `@api.model_create_multi`, `@api.constrains`, `@api.depends`),
  the `_tzs` ordering with the `Etc/*` entries last, the `country_timezones`
  caching.

## Not ported (todo!() in code)
- none — every symbol has a ported body.

## Dropped (no Rust equivalent needed)
- The tzinfo assertions of the Python source (`assert start_dt.tzinfo and
  end_dt.tzinfo`, the `ValueError('Provided datetimes needs to be timezoned')`
  of `_get_closest_work_time`, the `replace(tzinfo=UTC)` fixes of
  `_get_unusual_days`): in the port a naive datetime **is** naive-UTC by
  convention, so there is nothing to check.
- Python's `partial(self._work_intervals_batch, domain=..., ...)` of
  `plan_hours` / `plan_days`: the port fetches each window through the
  shared `window_intervals` helper with the same keyword arguments.
- `_get_unusual_days`'s `rrule(DAILY, start_dt, until=end_dt)`: the days of
  the period from `daily_range` (same inclusive semantics).
- The `defaultdict` / `set` idioms: insertion-ordered `Object`s and `Vec`s
  (Python dict order = insertion; Python set order is arbitrary — the port is
  deterministic, see Deviations).
- `_leave_intervals` / `_unavailable_intervals`' unused `tz` parameter: bound
  and dropped, like Python (kept for compatibility only).

## Deviations from the Python behaviour
- **Timezone representation**: `chrono-tz` is not a dependency of this crate
  (adding it is the integrator's call), so an aware datetime is a
  `DateTime<FixedOffset>` — the wall clock with the offset the timezone
  resolves to, exactly what a Python aware datetime carries in its tzinfo.
  The timezone *rules* are only consulted by the synchronous helpers of
  `timezones.rs` (`resolve_tz` = `Environment::tz` on a derived environment
  carrying only the name), never held across an `.await`. Consequences: (a)
  an invalid timezone name falls back on UTC where Python's `ZoneInfo(name)`
  raises `ValueError`; (b) wall-clock arithmetic on a single aware value
  keeps its resolved offset (Python re-derives it from the zone) — only
  relevant when a single arithmetic span crosses a DST transition; the
  day/window steps (`add_days`, `localize_wall`) DO re-derive per point.
- **Aware-datetime values**: an aware datetime crosses the dynamic calls as
  `[naive-UTC datetime, tz name]` (a bare `Value::Datetime` is naive-UTC,
  Python's "naive means UTC"); the interval bounds cross back as naive-UTC
  datetimes (the port's `Value::Datetime` convention) with the payloads as
  `["id", <id>]` / `["new", <hours>]` lists.
- **`resources_per_tz`**: Python `{ZoneInfo: recordset}` crosses as an
  insertion-ordered dict `{tz name: [resource ids]}`. Python's set iteration
  order is arbitrary; the port keeps insertion order (`all_resources`, the
  result maps), so the outputs are deterministic.
- **`{resource_id: Intervals}` results** cross as dicts keyed by the decimal
  id string, `"False"` for the calendar-level entry (`resource.id` of the
  empty recordset is `False`).
- **`_get_calendar_data_at`** is expected to return
  `{"<resource id>": {"resource_calendar_id": <id or false>, "hours_per_week":
  <float or false>, "hours_per_day": <float or false>}}`; a missing hours key
  counts as falsy, like Python's `None`.
- **`_works_on_date`**: the `_filter_by_date(date, lambda a: a._is_work_period())`
  callable crosses the dynamic call as two per-record predicates — the port
  filters by `_is_work_period` first, then calls `_filter_by_date(date)`
  (both are per-record predicates, the result set is the same).
- **`_is_duration_based`**: Python returns the empty recordset when the
  calendar has no attendances (falsy); the port always returns a bool with
  the same truthiness.
- **`country_timezones()`**: the Python reads `zone.tab` from the `tzdata`
  package first, then the OS paths; the port has no `tzdata` package, so only
  the filesystem paths (`PYTHONTZPATH` / the POSIX defaults) are searched —
  an empty mapping when none has the file, which is Python's result then.
- **`_compute_tz`**: the Python `self.env.context.get('tz') or self.env.user.tz
  or 'UTC'` treats the empty string as falsy; the port mirrors that with an
  explicit `filter(|tz| !tz.is_empty())`.
- **`plan_hours` / `plan_days` with `compute_leaves=True`**: Python builds the
  resources once via `resource._get_resources_per_tz()` (a `partial`); the
  port fetches the groups in every `window_intervals` call (the sibling
  method recomputes the same dict — observable only through query counts).

## Dependencies added
- none. `chrono-tz` is **not** in the crate's `Cargo.toml` (task forbids
  editing it) and the code is written against `chrono`'s concrete
  `FixedOffset` instead; if the integrator adds `chrono-tz = { workspace =
  true }`, `timezones.rs::resolve_tz` can return `chrono_tz::Tz` directly and
  the derived-environment trick disappears (the rest of the code is already
  offset-based and unchanged).

## For the integrator
- The sibling units this unit calls **dynamically** (nothing to rewrite, but
  they must exist at runtime with these conventions): `resource.resource` /
  `resource.calendar.attendance` / `resource.calendar.leaves` (unit
  resource-mdl-resource_calendar_attendance): `_is_work_period`,
  `_filter_by_date(date_value)` → recordset, `_to_dict` → list of dicts,
  `_copy_leave_vals` → dict, `_get_resources_per_tz` → `{tz name: [ids]}`,
  `_get_calendar_data_at(start_value, tz name)` → the dict above,
  `resource._is_flexible` → bool. `self._is_flexible` and the unit's own
  methods are dispatched by name through `recs.call(...)`, so `hr`'s
  overrides keep working.
- `timezones.rs::_TZS` is a local copy of the `base` port's
  `res_partner::_TZS` (the unit crate does not depend on `odoo_addon_base`);
  point the `tz` selection and this constant at the base one after the merge.
- `country_timezones()` is a local port of `odoo/modules/db.py:279` (a
  modules-loading file); if that file is ported later, `res_company.rs`'s
  `_compute_tz` should call the shared implementation instead of the local
  `timezones::country_timezones`.
- `_default_company_id` is registered as a model method (the Python
  `default=lambda self: self.env.company` of `company_id`); hr or other
  addons reading the field defaults see it as a normal default method.
- The `company_id` domain closure (`DomainSpec::Callable`) calls
  `env.companies()` per evaluation — the same as Python's
  `lambda self: [('id', 'in', self.env.companies.ids)]`.
- The generated scratch crate of this unit compiled clean at HEAD:
  `u.cmd resource-mdl-res_company check` (0 errors, 0 warnings) and
  `u.cmd resource-mdl-res_company test` (28 passed).
