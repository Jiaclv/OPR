//! Tests of the pure scheduling core (`intervals.rs`): the timezone-aware
//! arithmetic, the interval payload and the algorithm cores, with the expected
//! values of the Python source (resource_calendar.py).

use chrono::{DateTime, Duration as ChronoDuration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Utc};

use odoo_tools::date_utils::{float_to_time, time_max};
use odoo_tools::intervals::Intervals;

use super::*;

/// A fixed +02:00 timezone, so the tests are deterministic without DST.
fn tz_plus_two() -> FixedOffset {
    FixedOffset::east_opt(2 * 3600).expect("+02:00 is a valid offset")
}

fn dt(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(y, m, d)
        .expect("valid date")
        .and_hms_opt(h, mi, s)
        .expect("valid time")
}

fn local(tz: &FixedOffset, naive: NaiveDateTime) -> DateTime<FixedOffset> {
    localize(tz, naive)
}

#[test]
fn float_to_time_matches_python() {
    // odoo.tools.date_utils.float_to_time examples
    assert_eq!(float_to_time(0.0).unwrap(), NaiveTime::from_hms_opt(0, 0, 0).unwrap());
    assert_eq!(float_to_time(8.0).unwrap(), NaiveTime::from_hms_opt(8, 0, 0).unwrap());
    assert_eq!(float_to_time(8.5).unwrap(), NaiveTime::from_hms_opt(8, 30, 0).unwrap());
    // 24 hours: the edge case of the Python source
    assert_eq!(float_to_time(24.0).unwrap(), time_max());
}

#[test]
fn localize_wall_clock_and_instants() {
    let tz = tz_plus_two();
    // `datetime.combine(day, time, tzinfo=tz)` keeps the wall clock
    let noon = combine(&tz, NaiveDate::from_ymd_opt(2026, 5, 4).unwrap(), TIME_NOON);
    assert_eq!(noon.naive_local(), dt(2026, 5, 4, 12, 0, 0));
    // the instant is the wall time minus the offset
    assert_eq!(noon.with_timezone(&Utc).naive_utc(), dt(2026, 5, 4, 10, 0, 0));
    // the naive-UTC instants of the value model become aware UTC datetimes
    let instant = utc_instant(dt(2026, 5, 4, 10, 0, 0));
    assert_eq!(instant.with_timezone(&Utc).naive_utc(), dt(2026, 5, 4, 10, 0, 0));
}

#[test]
fn aware_arithmetic_is_wall_clock() {
    let tz = tz_plus_two();
    let start = local(&tz, dt(2026, 5, 4, 8, 0, 0));
    // Python: `dt + timedelta(hours=4)`
    let end = add_seconds(&start, 4.0 * 3600.0);
    assert_eq!(end.naive_local(), dt(2026, 5, 4, 12, 0, 0));
    // Python: `(stop - start).total_seconds() / 3600`
    assert_eq!(hours_between(&start, &end), 4.0);
    // Python: `dt + timedelta(days=6)`
    let week_end = localize(&tz, start.naive_local() + ChronoDuration::days(6));
    assert_eq!(week_end.naive_local(), dt(2026, 5, 10, 8, 0, 0));
    // Python: `dt - relativedelta(seconds=1)`
    let adjusted = add_seconds(&local(&tz, dt(2026, 5, 11, 0, 0, 0)), -1.0);
    assert_eq!(adjusted.naive_local(), dt(2026, 5, 10, 23, 59, 59));
}

#[test]
fn python_days_floors() {
    // Python: `timedelta(days=-1.5).days == -2` (floors, unlike num_days)
    assert_eq!(python_days(ChronoDuration::hours(-36)), -2);
    assert_eq!(python_days(ChronoDuration::hours(36)), 1);
    assert_eq!(python_days(ChronoDuration::days(7)), 7);
}

#[test]
fn daily_range_is_inclusive() {
    let from = NaiveDate::from_ymd_opt(2026, 5, 4).unwrap();
    let to = NaiveDate::from_ymd_opt(2026, 5, 8).unwrap();
    let days: Vec<NaiveDate> = daily_range(from, to).collect();
    assert_eq!(days.len(), 5);
    assert_eq!(days[0], from);
    assert_eq!(days[4], to);
    // a single-day range (Python: rrule(DAILY, d, until=d) yields d once)
    let days: Vec<NaiveDate> = daily_range(to, to).collect();
    assert_eq!(days, vec![to]);
}

#[test]
fn meta_union_dedups_like_a_recordset() {
    let a = Meta::from(vec![IntervalMeta::Id(1), IntervalMeta::Id(2)]);
    let b = Meta::from(vec![IntervalMeta::Id(2), IntervalMeta::New { duration_hours: 8.0 }]);
    let union = a.union(b);
    assert_eq!(union, Meta::from(vec![IntervalMeta::Id(1), IntervalMeta::Id(2), IntervalMeta::New { duration_hours: 8.0 }]));
    assert!(union.is_truthy());
    assert!(!Meta::empty().is_truthy());
}

#[test]
fn meta_values_roundtrip() {
    let meta: Meta = Meta::from(vec![IntervalMeta::Id(7), IntervalMeta::New { duration_hours: 4.5 }]);
    let value = meta_to_value(&meta);
    assert_eq!(meta_from_value(&value).unwrap(), meta);
}

#[test]
fn intervals_values_roundtrip() {
    let tz = tz_plus_two();
    let start = local(&tz, dt(2026, 5, 4, 8, 0, 0));
    let stop = local(&tz, dt(2026, 5, 4, 12, 0, 0));
    let intervals: CalIntervals = Intervals::with_keep_distinct(vec![(start, stop, Meta::from(vec![IntervalMeta::Id(3)]))], true);
    let value = intervals_to_value(&intervals);
    // the bounds crossed as naive UTC (10:00 local +02:00 = 08:00 UTC)
    let items = value.as_slice().expect("a list of intervals");
    assert_eq!(items.len(), 1);
    let triple = items[0].as_slice().expect("a triple");
    assert_eq!(triple[0].as_datetime().unwrap(), dt(2026, 5, 4, 6, 0, 0));
    assert_eq!(triple[1].as_datetime().unwrap(), dt(2026, 5, 4, 10, 0, 0));
    // parse back: the instants come back as aware UTC datetimes
    let parsed = intervals_from_value(&value).unwrap();
    assert_eq!(parsed.len(), intervals.len());
    let (s, e, m) = parsed.into_iter().next().unwrap();
    assert_eq!(s.with_timezone(&Utc).naive_utc(), dt(2026, 5, 4, 6, 0, 0));
    assert_eq!(e.with_timezone(&Utc).naive_utc(), dt(2026, 5, 4, 10, 0, 0));
    assert_eq!(m, Meta::from(vec![IntervalMeta::Id(3)]));
}

#[test]
fn intervals_map_values_roundtrip() {
    let tz = tz_plus_two();
    let start = local(&tz, dt(2026, 5, 4, 8, 0, 0));
    let stop = local(&tz, dt(2026, 5, 4, 12, 0, 0));
    let intervals: CalIntervals = Intervals::with_keep_distinct(vec![(start, stop, Meta::new())], true);
    let value = intervals_map_to_value(vec![(resource_key(Some(42)), intervals.clone()), (resource_key(None), intervals.clone())]);
    let got = intervals_map_get(&value, "42").unwrap();
    assert_eq!(got.len(), 1);
    let got = intervals_map_get(&value, "False").unwrap();
    assert_eq!(got.len(), 1);
    // Python: `result[resource.id]` raises KeyError on an unknown resource
    assert!(intervals_map_get(&value, "43").is_err());
}

#[test]
fn clip_base_result_keeps_distinct_and_clips() {
    let tz = tz_plus_two();
    let localize = |naive: NaiveDateTime| localize(&tz, naive);
    // one 8-12 attendance and one 13-17 attendance on the same day
    let base: BaseResult = vec![
        (dt(2026, 5, 4, 8, 0, 0), dt(2026, 5, 4, 12, 0, 0), Meta::from(vec![IntervalMeta::Id(1)])),
        (dt(2026, 5, 4, 13, 0, 0), dt(2026, 5, 4, 17, 0, 0), Meta::from(vec![IntervalMeta::Id(2)])),
    ];
    let bounds = (local(&tz, dt(2026, 5, 4, 0, 0, 0)), local(&tz, dt(2026, 5, 4, 23, 59, 59)));
    let intervals = clip_base_result(&base, &localize, bounds);
    // keep_distinct=True: two adjacent attendances stay two intervals
    let got: Vec<(NaiveDateTime, NaiveDateTime, Meta)> = intervals
        .into_iter()
        .map(|(s, e, m)| (s.naive_local(), e.naive_local(), m))
        .collect();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].0, dt(2026, 5, 4, 8, 0, 0));
    assert_eq!(got[1].1, dt(2026, 5, 4, 17, 0, 0));
    // clipping: a period starting at 10:00 cuts the first interval
    let bounds = (local(&tz, dt(2026, 5, 4, 10, 0, 0)), local(&tz, dt(2026, 5, 4, 23, 59, 59)));
    let intervals = clip_base_result(&base, &localize, bounds);
    let got: Vec<(NaiveDateTime, NaiveDateTime)> = intervals.into_iter().map(|(s, e, _)| (s.naive_local(), e.naive_local())).collect();
    assert_eq!(got[0], (dt(2026, 5, 4, 10, 0, 0), dt(2026, 5, 4, 12, 0, 0)));
}

#[test]
fn fully_flexible_covers_the_whole_period() {
    let tz = tz_plus_two();
    let start = local(&tz, dt(2026, 5, 4, 0, 0, 0));
    let end = local(&tz, dt(2026, 5, 5, 0, 0, 0));
    // Python: `hours = (end_dt - start_dt).total_seconds() / 3600`
    let hours = hours_between(&start, &end);
    assert_eq!(hours, 24.0);
    let (s, e, meta) = fully_flexible_interval(start, end, hours);
    assert_eq!(s, start);
    assert_eq!(e, end);
    assert_eq!(meta, Meta::from(vec![IntervalMeta::New { duration_hours: 24.0 }]));
}

#[test]
fn flexible_intervals_allocate_daily_targets() {
    let tz = tz_plus_two();
    let localize = |naive: NaiveDateTime| localize(&tz, naive);
    // a full week: 5 days of work at 8 hours per day / 40 per week,
    // starting Monday 2026-05-04 at 00:00
    let start = local(&tz, dt(2026, 5, 4, 0, 0, 0));
    let end = local(&tz, dt(2026, 5, 8, 23, 59, 59));
    let total = hours_between(&start, &end);
    let intervals = flexible_intervals(start, end, &localize, 40.0, 8.0, total);
    assert_eq!(intervals.len(), 5);
    // each interval is centered on 12:00 and is 8 hours long (08:00 - 16:00)
    for (s, e, meta) in &intervals {
        assert_eq!(s.naive_local().time(), NaiveTime::from_hms_opt(8, 0, 0).unwrap());
        assert_eq!(e.naive_local().time(), NaiveTime::from_hms_opt(16, 0, 0).unwrap());
        assert_eq!(meta.as_slice(), &[IntervalMeta::New { duration_hours: 8.0 }]);
    }
    // one per day from Monday to Friday
    let days: Vec<NaiveDate> = intervals.iter().map(|(s, _, _)| s.date_naive()).collect();
    assert_eq!(
        days,
        vec![
            NaiveDate::from_ymd_opt(2026, 5, 4).unwrap(),
            NaiveDate::from_ymd_opt(2026, 5, 5).unwrap(),
            NaiveDate::from_ymd_opt(2026, 5, 6).unwrap(),
            NaiveDate::from_ymd_opt(2026, 5, 7).unwrap(),
            NaiveDate::from_ymd_opt(2026, 5, 8).unwrap(),
        ]
    );
}

#[test]
fn flexible_intervals_stop_at_the_weekly_target() {
    let tz = tz_plus_two();
    let localize = |naive: NaiveDateTime| localize(&tz, naive);
    // hours_per_week=16, hours_per_day=8: only the first two days of the week
    // are filled (remaining_hours reaches 0), the rest of the period stays free
    let start = local(&tz, dt(2026, 5, 4, 0, 0, 0));
    let end = local(&tz, dt(2026, 5, 8, 23, 59, 59));
    let total = hours_between(&start, &end);
    let intervals = flexible_intervals(start, end, &localize, 16.0, 8.0, total);
    assert_eq!(intervals.len(), 2);
    let days: Vec<NaiveDate> = intervals.iter().map(|(s, _, _)| s.date_naive()).collect();
    assert_eq!(days, vec![NaiveDate::from_ymd_opt(2026, 5, 4).unwrap(), NaiveDate::from_ymd_opt(2026, 5, 5).unwrap()]);
}

#[test]
fn flexible_intervals_are_renewed_each_7_day_block() {
    let tz = tz_plus_two();
    let localize = |naive: NaiveDateTime| localize(&tz, naive);
    // the weekly target is recomputed for every 7-day block counted from the
    // period start (not calendar weeks): two weeks with a weekly target of 8
    // hours and 4 per day fill Mon+Tue of each week
    let start = local(&tz, dt(2026, 5, 4, 0, 0, 0));
    let end = local(&tz, dt(2026, 5, 15, 23, 59, 59));
    let total = hours_between(&start, &end);
    let intervals = flexible_intervals(start, end, &localize, 8.0, 4.0, total);
    assert_eq!(intervals.len(), 4);
    // the second block starts 7 days after the first one
    let first = intervals[0].0.date_naive();
    let third = intervals[2].0.date_naive();
    assert_eq!(third - first, ChronoDuration::days(7));
}

#[test]
fn flexible_intervals_clamp_to_the_period_bounds() {
    let tz = tz_plus_two();
    let localize = |naive: NaiveDateTime| localize(&tz, naive);
    // a period starting in the middle of the day: the first interval is
    // clamped to the period start and shifted so it stays allocate_hours long
    // (Python: `if start_time < day_period_start: start_time = day_period_start`,
    // and the daily target is then consumed, leaving nothing for the next day)
    let start = local(&tz, dt(2026, 5, 4, 10, 0, 0));
    let end = local(&tz, dt(2026, 5, 5, 23, 59, 59));
    let total = hours_between(&start, &end);
    let intervals = flexible_intervals(start.clone(), end, &localize, 8.0, 8.0, total);
    assert_eq!(intervals.len(), 1);
    // the first interval starts exactly at the period start
    assert_eq!(intervals[0].0, start);
    assert_eq!(intervals[0].1.naive_local(), dt(2026, 5, 4, 18, 0, 0));
}

#[test]
fn flexible_leave_bounds_cover_whole_days() {
    let tz = tz_plus_two();
    let dt0 = local(&tz, dt(2026, 5, 4, 9, 30, 0));
    let dt1 = local(&tz, dt(2026, 5, 6, 15, 0, 0));
    let (start, stop) = flexible_leave_bounds(&dt0, &dt1);
    assert_eq!(start.naive_local(), dt(2026, 5, 4, 0, 0, 0));
    assert_eq!(stop.naive_local().time(), NaiveTime::from_hms_micro_opt(23, 59, 59, 999_999).unwrap());
}

#[test]
fn split_hours_per_day_splits_at_midnight() {
    let tz = tz_plus_two();
    // a 23:00 → 02:00 interval spans two calendar days (a synthetic fully
    // flexible interval may do this); the split gives 1h on day 1 and 2h on
    // day 2
    let start = local(&tz, dt(2026, 5, 4, 23, 0, 0));
    let stop = local(&tz, dt(2026, 5, 5, 2, 0, 0));
    let intervals: CalIntervals = Intervals::with_keep_distinct(vec![(start, stop, Meta::new())], true);
    let day_hours = split_hours_per_day(&intervals);
    assert_eq!(
        day_hours,
        vec![
            (NaiveDate::from_ymd_opt(2026, 5, 4).unwrap(), 1.0),
            (NaiveDate::from_ymd_opt(2026, 5, 5).unwrap(), 2.0),
        ]
    );
    // an interval ending exactly at midnight leaves no empty bucket
    let start = local(&tz, dt(2026, 5, 4, 8, 0, 0));
    let stop = local(&tz, dt(2026, 5, 5, 0, 0, 0));
    let intervals: CalIntervals = Intervals::with_keep_distinct(vec![(start, stop, Meta::new())], true);
    let day_hours = split_hours_per_day(&intervals);
    assert_eq!(day_hours, vec![(NaiveDate::from_ymd_opt(2026, 5, 4).unwrap(), 16.0)]);
}

#[test]
fn days_data_days_rules() {
    let day = NaiveDate::from_ymd_opt(2026, 5, 4).unwrap();
    // a duration-based day counts proportionally: 4 hours of a 8-hour day
    let got = days_data_days(&[(day, 4.0)], &|_day| Some(8.0), &|_day| 8.0).unwrap();
    assert_eq!(got, 0.5);
    // ... and 8 hours of a 8-hour day counts for one day
    let got = days_data_days(&[(day, 8.0)], &|_day| Some(8.0), &|_day| 8.0).unwrap();
    assert_eq!(got, 1.0);
    // a zero-duration attendance falls through to `+= 0` (Python truthiness)
    let got = days_data_days(&[(day, 4.0)], &|_day| Some(0.0), &|_day| 8.0).unwrap();
    assert_eq!(got, 0.0);
    // no duration-based attendance: at most 3/4 of the reference day counts
    // for half a day, more for a whole day
    let got = days_data_days(&[(day, 6.0)], &|_day| None, &|_day| 8.0).unwrap();
    assert_eq!(got, 0.5);
    let got = days_data_days(&[(day, 6.1)], &|_day| None, &|_day| 8.0).unwrap();
    assert_eq!(got, 1.0);
    // Python: `day_days[day] = 0.5 if ... else 1` — an assignment, not an
    // accumulation: two days are summed, one day each
    let day2 = NaiveDate::from_ymd_opt(2026, 5, 5).unwrap();
    let got = days_data_days(&[(day, 8.0), (day2, 4.0)], &|_day| None, &|_day| 8.0).unwrap();
    assert_eq!(got, 1.5);
    // days are rounded to the closest thousandth (Python float_round 0.001)
    let got = days_data_days(&[(day, 2.0), (day2, 2.0)], &|_day| Some(3.0), &|_day| 8.0).unwrap();
    assert_eq!(got, 1.333);
}
