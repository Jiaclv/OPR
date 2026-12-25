//! Port of the pure scheduling machinery of
//! `odoo/addons/resource/models/resource_calendar.py` (unit
//! resource-mdl-res_company): the interval payload, the timezone-aware
//! arithmetic helpers and the algorithm cores the `resource.calendar`
//! computation API is built on.
//!
//! The Python computation API works on `odoo.tools.intervals.Intervals` of
//! `(start, stop, records)` triples of timezone-aware datetimes. The port's
//! intervals are [`Intervals`] of `DateTime<FixedOffset>` — the wall clock
//! with the offset the timezone resolved to, exactly what Python's aware
//! datetimes carry (see `super::timezones`). The attendance/leave recordsets
//! Python carries as the third element travel as [`IntervalMeta`] values: the
//! record id, or the `duration_hours` of an unsaved (`new()`) dummy
//! attendance.
//!
//! Aware datetimes cross the dynamic calls as `[naive-UTC datetime, tz name]`
//! pairs (a bare `Value::Datetime` is naive-UTC, like Python's "naive means
//! UTC"); the computed interval bounds cross back as naive-UTC datetimes and
//! the caller re-expresses them in the timezone it already knows.

use chrono::{DateTime, Duration as ChronoDuration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeZone as _, Utc};
use odoo::prelude::*;

use odoo_tools::date_utils::time_max;
use odoo_tools::float_utils::{float_round, RoundingMethod};
use odoo_tools::intervals::{Intervals, IntervalRecords};

/// Python `time.min` (00:00:00).
pub const TIME_MIN: NaiveTime = NaiveTime::MIN;
/// Python `time(12, 0)`: the center the synthetic intervals are placed on.
pub const TIME_NOON: NaiveTime = NaiveTime::from_hms_opt(12, 0, 0).expect("12:00 is a valid time");

/// The fixed UTC offset (`+00:00`) of the naive-UTC value model.
pub const UTC_OFFSET: FixedOffset = FixedOffset::east_opt(0).expect("00:00 is a valid offset");

// ---------------------------------------------------------------------------
// The interval payload (the third element of the Python triples).
// ---------------------------------------------------------------------------

/// The payload item of a computed interval: one attendance or leave record
/// (Python: the recordset itself is the third element of the triples).
#[derive(Clone, Debug, PartialEq)]
pub enum IntervalMeta {
    /// A saved record of `resource.calendar.attendance` / `resource.calendar.leaves`.
    Id(i64),
    /// An unsaved (`new()`) attendance holding only `duration_hours`
    /// (resource_calendar.py:452, :507 — the synthetic attendances of the
    /// flexible resources).
    New {
        /// The `duration_hours` of the new attendance.
        duration_hours: f64,
    },
}

/// One interval payload: Python's recordset (a set-like value supporting `|`).
/// A newtype over the record metas — the `IntervalRecords` implementation
/// cannot live on the foreign `Vec` type itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta(pub Vec<IntervalMeta>);

impl Meta {
    /// `set()` / an empty recordset.
    pub fn new() -> Meta {
        Meta(Vec::new())
    }
}

impl From<Vec<IntervalMeta>> for Meta {
    fn from(items: Vec<IntervalMeta>) -> Meta {
        Meta(items)
    }
}

impl From<IntervalMeta> for Meta {
    fn from(item: IntervalMeta) -> Meta {
        Meta(vec![item])
    }
}

impl FromIterator<IntervalMeta> for Meta {
    fn from_iter<I: IntoIterator<Item = IntervalMeta>>(items: I) -> Meta {
        Meta(items.into_iter().collect())
    }
}

impl std::ops::Deref for Meta {
    type Target = Vec<IntervalMeta>;
    fn deref(&self) -> &Vec<IntervalMeta> {
        &self.0
    }
}

impl std::ops::DerefMut for Meta {
    fn deref_mut(&mut self) -> &mut Vec<IntervalMeta> {
        &mut self.0
    }
}

impl IntervalRecords for Meta {
    fn empty() -> Self {
        Meta(Vec::new())
    }

    /// Python: `self | other` on a recordset — ids are deduplicated, the order
    /// of `self` first.
    fn union(mut self, other: Self) -> Self {
        for item in other.0 {
            if !self.0.contains(&item) {
                self.0.push(item);
            }
        }
        self
    }

    fn is_truthy(&self) -> bool {
        !self.0.is_empty()
    }
}

/// The `Intervals` of one timezone / one resource (Python: the
/// `Intervals(keep_distinct=True)` of the computation API).
pub type CalIntervals = Intervals<DateTime<FixedOffset>, Meta>;

/// The naive (timezone-free) base result of the attendance generation: the
/// per-day interval triples, localized per timezone afterwards (Python:
/// `base_result`, resource_calendar.py:382-409).
pub type BaseResult = Vec<(NaiveDateTime, NaiveDateTime, Meta)>;

// ---------------------------------------------------------------------------
// Timezone-aware arithmetic on `DateTime<FixedOffset>`.
// ---------------------------------------------------------------------------

/// Python `naive.replace(tzinfo=tz)` for a tzinfo that is already a resolved
/// offset (a fixed offset resolves every wall time).
pub fn localize(tz: &FixedOffset, naive: NaiveDateTime) -> DateTime<FixedOffset> {
    tz.from_local_datetime(&naive)
        .single()
        .expect("a fixed offset resolves every wall time")
}

/// Python `datetime.combine(day, time, tzinfo=tz)` for a tzinfo that is
/// already a resolved offset.
pub fn combine(tz: &FixedOffset, day: NaiveDate, time: NaiveTime) -> DateTime<FixedOffset> {
    localize(tz, NaiveDateTime::new(day, time))
}

/// Python `dt + timedelta(seconds=...)` on an aware datetime whose offset
/// does not change over the span (wall-clock arithmetic within one interval).
pub fn add_seconds(dt: &DateTime<FixedOffset>, seconds: f64) -> DateTime<FixedOffset> {
    let delta = ChronoDuration::microseconds((seconds * 1_000_000.0).round() as i64);
    let tz = *dt.offset();
    tz.from_local_datetime(&(dt.naive_local() + delta))
        .single()
        .expect("a fixed offset resolves every wall time")
}

/// Python `(stop - start).total_seconds() / 3600` on aware datetimes: the
/// duration between the two instants in hours.
pub fn hours_between(start: &DateTime<FixedOffset>, stop: &DateTime<FixedOffset>) -> f64 {
    let delta = *stop - *start;
    delta.num_microseconds().unwrap_or_else(|| {
        // beyond the microsecond range of chrono (292 years): fall back on
        // whole seconds, like Python's float `total_seconds()`
        delta.num_seconds() * 1_000_000
    }) as f64
        / 3_600_000_000.0
}

/// Python `timedelta.days`: the whole days of a duration, floored (Python
/// floors towards -infinity; chrono's `num_days` truncates towards zero).
pub fn python_days(delta: ChronoDuration) -> i64 {
    delta.num_seconds().div_euclid(86_400)
}

/// Python `rrule(DAILY, start, until=stop)`: every day from `start` to `stop`
/// (both included).
pub fn daily_range(start: NaiveDate, stop: NaiveDate) -> impl Iterator<Item = NaiveDate> {
    std::iter::successors(Some(start), move |day| Some(*day + ChronoDuration::days(1)))
        .take_while(move |day| *day <= stop)
}

/// A naive-UTC datetime of the value model as an aware UTC datetime (Python:
/// `naive.replace(tzinfo=UTC)`).
pub fn utc_instant(naive_utc: NaiveDateTime) -> DateTime<FixedOffset> {
    UTC_OFFSET.from_utc_datetime(&naive_utc)
}

// ---------------------------------------------------------------------------
// The aware-datetime value convention.
// ---------------------------------------------------------------------------

/// Split an aware-datetime value (`[naive UTC, tz name]`, or a bare naive
/// datetime which means UTC) into its instant and its timezone name.
pub fn split_aware_value(value: &Value) -> OdooResult<(NaiveDateTime, String)> {
    match value {
        Value::Array(pair) if pair.len() == 2 => {
            let dt = pair
                .first()
                .and_then(Value::as_datetime)
                .ok_or_else(|| OdooError::internal("aware datetime value: the first element is not a datetime"))?;
            let name = pair
                .get(1)
                .and_then(Value::as_str)
                .ok_or_else(|| OdooError::internal("aware datetime value: the second element is not a timezone name"))?;
            Ok((dt, name.to_string()))
        }
        _ => {
            let dt = value.as_datetime().ok_or_else(|| {
                OdooError::internal("expected an aware datetime ([naive UTC, tz name] or a naive datetime)")
            })?;
            Ok((dt, "UTC".to_string()))
        }
    }
}

/// An aware datetime as a `Value`: `[naive-UTC datetime, tz name]`.
pub fn aware_to_value(dt: &DateTime<FixedOffset>, tz_name: &str) -> Value {
    v!([Value::from(dt.with_timezone(&Utc).naive_utc()), tz_name])
}

// ---------------------------------------------------------------------------
// The interval values (the `{resource_id: Intervals}` results).
// ---------------------------------------------------------------------------

/// The dict key of a resource id (Python `resource.id`: `False` for the
/// calendar-level entry of the empty recordset).
pub fn resource_key(id: Option<i64>) -> String {
    match id {
        Some(id) => id.to_string(),
        None => "False".to_string(),
    }
}

/// A naive-UTC instant as a `Value::Datetime`.
pub fn datetime_to_value(dt: &DateTime<FixedOffset>) -> Value {
    Value::from(dt.with_timezone(&Utc).naive_utc())
}

/// One payload as a `Value`: `["id", <id>]` / `["new", <duration_hours>]` lists.
pub fn meta_to_value(meta: &Meta) -> Value {
    Value::from_vec(meta.iter().map(|item| match item {
        IntervalMeta::Id(id) => v!(["id", *id]),
        IntervalMeta::New { duration_hours } => v!(["new", *duration_hours]),
    }))
}

/// Parse a payload value produced by [`meta_to_value`].
pub fn meta_from_value(value: &Value) -> OdooResult<Meta> {
    let items = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("interval payload value is not a list"))?;
    let mut meta = Vec::new();
    for item in items {
        let parts = item
            .as_slice()
            .ok_or_else(|| OdooError::internal("interval payload item is not a pair"))?;
        match parts.first().and_then(Value::as_str) {
            Some("id") => {
                let id = parts
                    .get(1)
                    .and_then(Value::as_i64)
                    .ok_or_else(|| OdooError::internal("interval payload id is not an integer"))?;
                meta.push(IntervalMeta::Id(id));
            }
            Some("new") => {
                let duration_hours = parts
                    .get(1)
                    .and_then(Value::as_f64)
                    .ok_or_else(|| OdooError::internal("interval payload duration is not a float"))?;
                meta.push(IntervalMeta::New { duration_hours });
            }
            _ => return Err(OdooError::internal("unknown interval payload item")),
        }
    }
    Ok(Meta(meta))
}

/// One interval as a `Value`: `[start, stop, payload]`, the bounds as
/// naive-UTC datetimes (the port's `Value::Datetime` convention).
pub fn interval_to_value(interval: &(DateTime<FixedOffset>, DateTime<FixedOffset>, Meta)) -> Value {
    v!([datetime_to_value(&interval.0), datetime_to_value(&interval.1), meta_to_value(&interval.2)])
}

/// An intervals result as a `Value` (Python: one `Intervals`).
pub fn intervals_to_value(intervals: &CalIntervals) -> Value {
    Value::from_vec(
        intervals
            .iter()
            .map(|(start, stop, meta)| interval_to_value(&(start.clone(), stop.clone(), meta.clone()))),
    )
}

/// Parse an intervals value produced by [`intervals_to_value`]: the bounds
/// cross as naive UTC (the port's `Value::Datetime` convention) and come back
/// as aware UTC datetimes keeping their instants. The consumers re-express
/// them in the timezone they need through `super::timezones` (the instants are
/// what the subtraction and the comparisons work on).
pub fn intervals_from_value(value: &Value) -> OdooResult<CalIntervals> {
    let items = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("intervals value is not a list"))?;
    let mut triples = Vec::new();
    for item in items {
        let triple = item
            .as_slice()
            .ok_or_else(|| OdooError::internal("interval value is not a triple"))?;
        if triple.len() != 3 {
            return Err(OdooError::internal("interval value is not a triple"));
        }
        let start = triple
            .first()
            .and_then(Value::as_datetime)
            .ok_or_else(|| OdooError::internal("interval start is not a datetime"))?;
        let stop = triple
            .get(1)
            .and_then(Value::as_datetime)
            .ok_or_else(|| OdooError::internal("interval stop is not a datetime"))?;
        let meta = meta_from_value(triple.get(2).unwrap_or(&Value::Null))?;
        triples.push((utc_instant(start), utc_instant(stop), meta));
    }
    Ok(Intervals::with_keep_distinct(triples, true))
}

/// An interval map keyed by resource id (Python `{resource.id: Intervals}`,
/// the `False` key for the calendar-level entry) as a `Value` object.
pub fn intervals_map_to_value(entries: Vec<(String, CalIntervals)>) -> Value {
    let mut object = Object::new();
    for (key, intervals) in entries {
        object.insert(key, intervals_to_value(&intervals));
    }
    Value::from(object)
}

/// Parse an interval-map value (as produced by [`intervals_map_to_value`]) and
/// give the intervals of `key`, like Python's `result[resource.id]`. A missing
/// key is the `KeyError` of the Python source.
pub fn intervals_map_get(value: &Value, key: &str) -> OdooResult<CalIntervals> {
    let object = value
        .as_object()
        .ok_or_else(|| OdooError::internal("interval map value is not a dict"))?;
    let intervals = object
        .get(key)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?} in the interval map")))?;
    intervals_from_value(intervals)
}

// ---------------------------------------------------------------------------
// The algorithm cores (the bodies of the computation API that are pure).
// ---------------------------------------------------------------------------

/// Python: the `result_per_tz` comprehension (resource_calendar.py:415-421) —
/// clip the naive base result to the period bounds expressed in `tz`, the wall
/// times being interpreted in the timezone (`replace(tzinfo=tz)`).
///
/// `localize` is the timezone resolution of the caller (Python:
/// `naive.replace(tzinfo=tz)`), bound to one timezone.
pub fn clip_base_result(
    base: &BaseResult,
    localize: &dyn Fn(NaiveDateTime) -> DateTime<FixedOffset>,
    bounds: (DateTime<FixedOffset>, DateTime<FixedOffset>),
) -> CalIntervals {
    let (low, high) = bounds;
    Intervals::with_keep_distinct(
        base.iter().map(|(start, stop, meta)| {
            (
                low.clone().max(localize(*start)),
                high.clone().min(localize(*stop)),
                meta.clone(),
            )
        }),
        true,
    )
}

/// Python: the fully-flexible branch of `_attendance_intervals_batch`
/// (resource_calendar.py:450-455) — a single interval covering the whole
/// period, with a dummy attendance of the period's hours.
pub fn fully_flexible_interval(
    start_datetime: DateTime<FixedOffset>,
    end_datetime: DateTime<FixedOffset>,
    hours: f64,
) -> (DateTime<FixedOffset>, DateTime<FixedOffset>, Meta) {
    (start_datetime, end_datetime, Meta::from(IntervalMeta::New { duration_hours: hours }))
}

/// Python: the flexible-with-targets branch of `_attendance_intervals_batch`
/// (resource_calendar.py:456-517) — one interval per day of at most
/// `max_hours_per_day`, centered on 12:00, until `full_time_required_hours`
/// (`hours_per_week`) is reached in each 7-day block counted from
/// `start_datetime` (not calendar weeks).
///
/// `total_hours` is `(end_dt - start_dt).total_seconds() / 3600` of the
/// *original* period bounds (Python computes it from `start_dt`/`end_dt`, not
/// from the timezone-localized datetimes). `localize` is the timezone
/// resolution of the caller (Python: `datetime.combine(day, time, tzinfo=tz)`).
pub fn flexible_intervals(
    start_datetime: DateTime<FixedOffset>,
    end_datetime: DateTime<FixedOffset>,
    localize: &dyn Fn(NaiveDateTime) -> DateTime<FixedOffset>,
    full_time_required_hours: f64,
    max_hours_per_day: f64,
    total_hours: f64,
) -> Vec<(DateTime<FixedOffset>, DateTime<FixedOffset>, Meta)> {
    // the wall-clock arithmetic of the Python source: `dt + timedelta`
    let add = |dt: &DateTime<FixedOffset>, delta: ChronoDuration| -> DateTime<FixedOffset> {
        localize(dt.naive_local() + delta)
    };
    // Python: `end_datetime_adjusted = end_datetime - relativedelta(seconds=1)`
    let end_date = add(&end_datetime, ChronoDuration::seconds(-1));
    // Python: `start_date = start_datetime`

    let mut intervals = Vec::new();
    let mut current_start_day = start_datetime.clone();
    while current_start_day <= end_date {
        let current_end_of_week = add(&current_start_day, ChronoDuration::days(6));
        let week_start = current_start_day.clone().max(start_datetime.clone());
        let week_end = current_end_of_week.min(end_date.clone());

        let prior_hours = if current_start_day < start_datetime {
            // Python: `(start_date - current_start_day).days`
            let prior_days = python_days(start_datetime - current_start_day);
            full_time_required_hours.min(max_hours_per_day * prior_days as f64)
        } else {
            0.0
        };

        let mut remaining_hours = (full_time_required_hours - prior_hours).max(0.0);
        remaining_hours = remaining_hours.min(total_hours);

        let mut current_day = week_start;
        while current_day <= week_end {
            if remaining_hours > 0.0 {
                let day_start = localize(NaiveDateTime::new(current_day.date_naive(), TIME_MIN));
                let day_end = localize(NaiveDateTime::new(current_day.date_naive(), time_max()));
                let day_period_start = start_datetime.clone().max(day_start);
                let day_period_end = end_datetime.clone().min(day_end);
                let allocate_hours = max_hours_per_day
                    .min(remaining_hours)
                    .min(hours_between(&day_period_start, &day_period_end));
                remaining_hours -= allocate_hours;

                // Create interval centered at 12:00 PM
                // Python: `midpoint ± timedelta(hours=allocate_hours / 2)`
                let midpoint = localize(NaiveDateTime::new(current_day.date_naive(), TIME_NOON));
                let mut start_time = add_seconds(&midpoint, -allocate_hours / 2.0 * 3600.0);
                let mut end_time = add_seconds(&midpoint, allocate_hours / 2.0 * 3600.0);

                if start_time < day_period_start {
                    start_time = day_period_start.clone();
                    end_time = add_seconds(&start_time, allocate_hours * 3600.0);
                } else if end_time > day_period_end {
                    end_time = day_period_end.clone();
                    start_time = add_seconds(&end_time, -allocate_hours * 3600.0);
                }

                let dummy_attendance = Meta::from(IntervalMeta::New { duration_hours: allocate_hours });
                intervals.push((start_time, end_time, dummy_attendance));
            }
            current_day = add(&current_day, ChronoDuration::days(1));
        }
        current_start_day = add(&current_start_day, ChronoDuration::days(7));
    }
    intervals
}

/// Python: the hook body of `_handle_flexible_leave_interval`
/// (resource_calendar.py:522-536) — the leave bounds are extended to whole
/// days: from 00:00 on the day of ``dt0`` to 23:59:59.999999 on the day of
/// ``dt1``, in their timezone (the timezone of ``dt0``, Python `dt0.tzinfo`).
pub fn flexible_leave_bounds(dt0: &DateTime<FixedOffset>, dt1: &DateTime<FixedOffset>) -> (DateTime<FixedOffset>, DateTime<FixedOffset>) {
    let tz = *dt0.offset();
    (
        combine(&tz, dt0.date_naive(), TIME_MIN),
        combine(&tz, dt1.date_naive(), time_max()),
    )
}

/// Python truthiness of a float (0.0 is falsy), used on the duration sums.
fn float_is_truthy(value: f64) -> bool {
    value != 0.0
}

/// The per-day hour buckets of [`split_hours_per_day`] and the per-day day
/// counts of [`days_data_days`]: an insertion-ordered small map (Python dict).
/// A `Vec` of pairs stands in for `IndexMap` (not a dependency of this crate);
/// the periods involved are days, so the linear lookups stay small.
type DayMap = Vec<(NaiveDate, f64)>;

fn day_map_add(map: &mut DayMap, day: NaiveDate, hours: f64) {
    if let Some(entry) = map.iter_mut().find(|(key, _)| *key == day) {
        entry.1 += hours;
    } else {
        map.push((day, hours));
    }
}

/// Python: the per-day splitting of `_get_attendance_intervals_days_data`
/// (resource_calendar.py:752-765) — the hours of the intervals grouped by
/// calendar day (an interval synthesized for a fully flexible calendar can
/// span several days at once: it is split at midnight, so each day gets its
/// own bucket; there is no empty bucket for an interval ending at midnight).
pub fn split_hours_per_day(intervals: &CalIntervals) -> Vec<(NaiveDate, f64)> {
    let mut day_hours: DayMap = Vec::new();
    for (start, stop, _meta) in intervals.iter() {
        let mut day_start = start.clone();
        while day_start < *stop {
            let next_day_start = combine(&day_start.offset().to_owned(), day_start.date_naive() + ChronoDuration::days(1), TIME_MIN);
            let day_end = stop.clone().min(next_day_start);
            day_map_add(&mut day_hours, day_start.date_naive(), hours_between(&day_start, &day_end));
            day_start = day_end;
        }
    }
    day_hours
}

/// Python: the day-counting loop of `_get_attendance_intervals_days_data`
/// (resource_calendar.py:767-775) — for each day: when the calendar has
/// duration-based attendances on it, the day counts for
/// `hours / sum(their duration_hours)` (proportional); otherwise 0.5 day when
/// its hours are at most 3/4 of the reference hours of the day, else 1 day.
///
/// `duration_based_hours_per_day(day)` gives `sum(duration_hours)` when the
/// calendar has duration-based attendances on `day` (Python: the truthy
/// `attendances` of `_filter_by_date`), `None` when it has none;
/// `reference_hours_per_day(day)` is `_get_reference_hours_per_day`.
pub fn days_data_days(
    day_hours: &[(NaiveDate, f64)],
    duration_based_hours_per_day: &dyn Fn(NaiveDate) -> Option<f64>,
    reference_hours_per_day: &dyn Fn(NaiveDate) -> f64,
) -> OdooResult<f64> {
    let mut day_days: DayMap = Vec::new();
    for (day, hours) in day_hours {
        match duration_based_hours_per_day(*day) {
            Some(hours_per_day) if float_is_truthy(hours_per_day) => {
                day_map_add(&mut day_days, *day, hours / hours_per_day);
            }
            Some(_) => {
                // Python: `day_days[day] += hours / hours_per_day if hours_per_day else 0`
                day_map_add(&mut day_days, *day, 0.0);
            }
            None => {
                // A day is only a full one above 3 / 4 of the theoretical day,
                // below that it is half a day. Python: an assignment, not an
                // accumulation.
                let reference_hours = reference_hours_per_day(*day);
                let days = if *hours <= reference_hours * 3.0 / 4.0 { 0.5 } else { 1.0 };
                if let Some(entry) = day_days.iter_mut().find(|(key, _)| key == day) {
                    entry.1 = days;
                } else {
                    day_days.push((*day, days));
                }
            }
        }
    }
    // Round the number of days to the closest thousandth of a day.
    let days = day_days.iter().map(|(_, value)| *value).sum();
    float_round(days, None, Some(0.001), RoundingMethod::HalfUp)
}

#[cfg(test)]
#[path = "intervals_tests.rs"]
mod tests;
