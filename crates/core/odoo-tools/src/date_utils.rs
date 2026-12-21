//! Port of `odoo/tools/date_utils.py` (unit: tools-d).
//!
//! Date helpers and the `RelativeDelta` port of `dateutil.relativedelta`
//! ([`relative_delta`]). Deviations from the Python source (details in the
//! status file):
//!
//! * `babel` is not ported: `all_timezones` uses the chrono-tz timezone list
//!   and `weeknumber`/`weekstart`/`weekend` take a small [`Locale`] value
//!   instead of a `babel.Locale`;
//! * `parse_date(value, env)` needs the ORM (`Datetime.context_timestamp`,
//!   `res.lang`): the environment is replaced by explicit arguments;
//! * aware datetimes do not exist in the value model — naive datetimes are UTC
//!   (`localized`, `to_timezone`, `date_range` naive branches only).

use chrono::TimeZone as _;
use chrono::{DateTime, Datelike, Duration as ChronoDuration, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc};
use chrono_tz::Tz;
use once_cell::sync::Lazy;
use odoo::prelude::*;
use regex::Regex;

use crate::float_utils::{float_round, RoundingMethod};

// The `#[path]` keeps the submodule working in the porting unit scratch crates,
// which load this file through a `#[path]` attribute themselves; the real crate
// resolves the same location (`src/date_utils/relative_delta.rs`).
#[path = "date_utils/relative_delta.rs"]
pub mod relative_delta;
pub use relative_delta::{RelativeDelta, Weekday, WEEKDAYS, MO, SA, SU, TH, TU, WE, FR};

/// Python `time.max`: 23:59:59.999999.
pub fn time_max() -> NaiveTime {
    NaiveTime::from_hms_micro_opt(23, 59, 59, 999_999).unwrap()
}

/// `calendar.monthrange(year, month)[1]` — the number of days in the month.
fn days_in_month(year: i32, month: u32) -> u32 {
    RelativeDelta::days_in_month(year, month)
}

/// Port of `all_timezones` (date_utils.py:26): the timezones that are
/// available, cached (`func.lazy` in Python, a `Lazy` static here). babel is
/// not ported; the chrono-tz timezone list (IANA names and aliases) is used
/// instead, sorted for determinism.
pub fn all_timezones() -> &'static [String] {
    static ALL: Lazy<Vec<String>> = Lazy::new(|| {
        let mut names: Vec<String> = chrono_tz::TZ_VARIANTS.iter().map(|tz| tz.name().to_string()).collect();
        names.sort();
        names
    });
    &ALL
}

/// `TRUNCATE_TODAY` (date_utils.py:35): `relativedelta(microsecond=0,
/// second=0, minute=0, hour=0)`.
pub const TRUNCATE_TODAY: RelativeDelta = RelativeDelta {
    years: 0,
    months: 0,
    days: 0,
    leapdays: 0,
    hours: 0,
    minutes: 0,
    seconds: 0,
    microseconds: 0,
    year: None,
    month: None,
    day: None,
    weekday: None,
    hour: Some(0),
    minute: Some(0),
    second: Some(0),
    microsecond: Some(0),
};

/// `TRUNCATE_UNIT` (date_utils.py:36): the truncate delta per (singular) unit.
pub fn truncate_unit(unit: &str) -> Option<RelativeDelta> {
    match unit {
        "day" | "month" | "year" | "week" => Some(TRUNCATE_TODAY),
        "hour" => Some(RelativeDelta { minute: Some(0), second: Some(0), microsecond: Some(0), ..TRUNCATE_TODAY }),
        "minute" => Some(RelativeDelta { second: Some(0), microsecond: Some(0), ..TRUNCATE_TODAY }),
        "second" => Some(RelativeDelta { microsecond: Some(0), ..TRUNCATE_TODAY }),
        _ => None,
    }
}

/// `WEEKDAY_NUMBER` (date_utils.py:45): weekday name → ISO number (0 = Monday).
pub fn weekday_number(name: &str) -> Option<u32> {
    match name {
        "monday" => Some(0),
        "tuesday" => Some(1),
        "wednesday" => Some(2),
        "thursday" => Some(3),
        "friday" => Some(4),
        "saturday" => Some(5),
        "sunday" => Some(6),
        _ => None,
    }
}

/// `_SHORT_DATE_UNIT` (date_utils.py:50): the suffix of a relative-date term →
/// the relativedelta field name (plural).
fn short_date_unit(suffix: char) -> Option<&'static str> {
    match suffix {
        'd' => Some("days"),
        'm' => Some("months"),
        'y' => Some("years"),
        'w' => Some("weeks"),
        'H' => Some("hours"),
        'M' => Some("minutes"),
        'S' => Some("seconds"),
        _ => None,
    }
}

/// Python `date | datetime` — the `D` TypeVar of `date_utils.py` — as one
/// value. Comparing a `Date` with a `Datetime` orders the date first (Python
/// would raise `TypeError`; only same-kind comparisons are meaningful).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DateOrDatetime {
    Date(NaiveDate),
    Datetime(NaiveDateTime),
}

impl From<NaiveDate> for DateOrDatetime {
    fn from(d: NaiveDate) -> Self {
        DateOrDatetime::Date(d)
    }
}

impl From<NaiveDateTime> for DateOrDatetime {
    fn from(dt: NaiveDateTime) -> Self {
        DateOrDatetime::Datetime(dt)
    }
}

impl DateOrDatetime {
    /// The date, when this is a date.
    pub fn as_date(self) -> Option<NaiveDate> {
        match self {
            DateOrDatetime::Date(d) => Some(d),
            _ => None,
        }
    }

    /// The datetime, when this is a datetime.
    pub fn as_datetime(self) -> Option<NaiveDateTime> {
        match self {
            DateOrDatetime::Datetime(dt) => Some(dt),
            _ => None,
        }
    }
}

/// Python `time | timedelta` for [`time_to_float`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimeOrTimedelta {
    Time(NaiveTime),
    Timedelta(TimeDelta),
}

impl From<NaiveTime> for TimeOrTimedelta {
    fn from(t: NaiveTime) -> Self {
        TimeOrTimedelta::Time(t)
    }
}

impl From<TimeDelta> for TimeOrTimedelta {
    fn from(t: TimeDelta) -> Self {
        TimeOrTimedelta::Timedelta(t)
    }
}

/// Port of `float_to_time` (date_utils.py:77): convert a number of hours into
/// a time object. Invalid times (Python `ValueError`) become
/// `OdooError::Internal`.
pub fn float_to_time(hours: f64) -> OdooResult<NaiveTime> {
    let (fractional, integral) = (hours.fract(), hours.trunc());
    let mut hour = integral as i64;
    let mut minute = float_round(60.0 * fractional, Some(0), None, RoundingMethod::HalfUp)? as i64;
    // Rounding the minutes can carry over to a full hour, e.g. 16.9959 hours
    // gives 59.75 -> 60 minutes. ``time(hour, 60)`` is invalid, so carry the
    // extra minute into the hour.
    if minute == 60 {
        hour += 1;
        minute = 0;
    }
    if hour == 24 && minute == 0 {
        // edge case for 24h
        return Ok(time_max());
    }
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        // Python: time(hour, minute, 0) → ValueError
        return Err(OdooError::internal(format!("float_to_time({hours}): hour must be in 0..23")));
    }
    Ok(NaiveTime::from_hms_opt(hour as u32, minute as u32, 0).expect("validated hours and minutes"))
}

/// Port of `time_to_float` (date_utils.py:93): convert a time object to a
/// number of hours.
pub fn time_to_float(duration: TimeOrTimedelta) -> f64 {
    match duration {
        TimeOrTimedelta::Timedelta(delta) => delta.total_seconds() / 3600.0,
        TimeOrTimedelta::Time(t) => {
            if t == time_max() {
                return 24.0;
            }
            let seconds = (t.nanosecond() / 1_000) as f64 / 1_000_000.0 + t.second() as f64 + t.minute() as f64 * 60.0;
            seconds / 3600.0 + t.hour() as f64
        }
    }
}

/// Port of `localized` (date_utils.py:103): when missing, add tzinfo to a
/// datetime. In the value model datetimes are naive UTC, so the naive input is
/// interpreted as UTC; aware datetimes (Python callers keeping their tzinfo)
/// are already localized from chrono's point of view.
pub fn localized(dt: NaiveDateTime) -> DateTime<Utc> {
    Utc.from_utc_datetime(&dt)
}

/// Port of `to_timezone` (date_utils.py:108): get a function converting a
/// datetime to another localized datetime. In the naive-UTC value model: with
/// a timezone, naive-UTC inputs become the wall-clock time in `tz` (returned
/// as a naive datetime to be paired with the timezone); with `None` (Python:
/// convert to naive UTC), inputs are returned unchanged as they already are
/// naive UTC.
pub fn to_timezone(tz: Option<Tz>) -> Box<dyn Fn(NaiveDateTime) -> NaiveDateTime> {
    match tz {
        None => Box::new(|dt: NaiveDateTime| dt),
        Some(tz) => Box::new(move |dt: NaiveDateTime| Utc.from_utc_datetime(&dt).with_timezone(&tz).naive_local()),
    }
}

/// Attach `tz` to a naive wall-clock time the way Python does with `fold=0`:
/// for ambiguous times take the earlier offset, for gaps use the offset that
/// was in effect just before the transition.
fn localize_naive(naive: NaiveDateTime, tz: Tz) -> DateTime<Tz> {
    use chrono::Offset as _;
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => dt,
        LocalResult::Ambiguous(earliest, _) => earliest,
        LocalResult::None => {
            // a gap: use the offset in effect one day before the wall time
            let probe = naive - ChronoDuration::days(1);
            let offset = tz.offset_from_utc_datetime(&probe);
            Utc.from_utc_datetime(&(naive - offset.fix())).with_timezone(&tz)
        }
    }
}

/// `%Y-%m-%d` (also `%Y%m%d`), like Python `date.fromisoformat` on short
/// values.
fn parse_iso_date_only(value: &str) -> Option<NaiveDate> {
    let s = value.trim();
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(s, "%Y%m%d"))
        .ok()
}

/// Naive ISO datetimes: `T` or space separated, seconds and fraction optional.
fn parse_iso_datetime_naive(value: &str) -> Option<NaiveDateTime> {
    let s = value.trim();
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(dt);
        }
    }
    None
}

/// Port of `parse_iso_date` (date_utils.py:115): parse an ISO encoded string
/// to a date or datetime.
///
/// :raises ValueError: when the format is invalid or has a timezone
/// (an `OdooError::Internal` here).
pub fn parse_iso_date(value: &str) -> OdooResult<DateOrDatetime> {
    static WITH_TZ: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})$").unwrap());
    let invalid = || OdooError::internal(format!("Invalid iso string {value:?}"));
    // Looks like ISO format
    if value.chars().count() <= 10 {
        return parse_iso_date_only(value).map(DateOrDatetime::Date).ok_or_else(invalid);
    }
    if parse_iso_datetime_naive(value).is_none() {
        if WITH_TZ.is_match(value.trim()) {
            return Err(OdooError::internal(format!(
                "expecting only datetimes with no timezone: {value:?}"
            )));
        }
        return Err(invalid());
    }
    Ok(DateOrDatetime::Datetime(parse_iso_datetime_naive(value).expect("checked above")))
}

/// Port of `parse_date` (date_utils.py:129): parse a technical date string
/// into a date or datetime.
///
/// This supports ISO formatted dates and dates relative to now.
/// `parse_iso_date` is used if the input starts with `\d+-`.
/// Otherwise, the date is computed by starting from now at user's timezone.
/// We can also start 'today' (resulting in a date type). Then we apply offsets:
///
/// - we can add 'd', 'w', 'm', 'y', 'H', 'M', 'S':
///   days, weeks, months, years, hours, minutes, seconds
///   - "+3d" to add 3 days
///   - "-1m" to subtract one month
/// - we can set a part of the date which will reset to midnight or only lower
///   date parts
///   - "=1d" sets first day of month at midnight
///   - "=6m" sets June and resets to midnight
///   - "=3H" sets time to 3:00:00
/// - weekdays are handled similarly
///   - "=tuesday" sets to Tuesday of the current week at midnight
///   - "+monday" goes to next Monday (no change if we are on Monday)
///   - "=week_start" sets to the first day of the current week, according to
///     the locale
///
/// The DSL for relative dates is as follows:
/// ```text
/// relative_date := ('today' | 'now')? offset*
/// offset := date_rel | time_rel | weekday
/// date_rel := (regex) [=+-]\d+[dwmy]
/// time_rel := (regex) [=+-]\d+[HMS]
/// weekday := [=+-] ('monday' | ... | 'sunday' | 'week_start')
/// ```
///
/// An equivalent function in JavaScript is `parseSmartDateInput`.
///
/// The ORM environment of the Python source is replaced by explicit
/// arguments: `now` is the current datetime in the user's timezone (what
/// `Datetime.context_timestamp(env['base'], Datetime.now())` returns) and
/// `week_start` is the first day of the week from `res.lang`, already
/// converted to 0-based (0 = Monday … 6 = Sunday).
pub fn parse_date(value: &str, now: DateTime<Tz>, week_start: u32) -> OdooResult<DateOrDatetime> {
    static REL_START: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d+-").unwrap());
    if REL_START.is_match(value) {
        return parse_iso_date(value);
    }

    enum Dtd {
        Date(NaiveDate),
        Dt(DateTime<Tz>),
    }
    impl Dtd {
        fn weekday_num(&self, week_start: u32) -> i64 {
            let weekday = match self {
                Dtd::Date(d) => d.weekday().num_days_from_monday(),
                Dtd::Dt(d) => d.weekday().num_days_from_monday(),
            };
            (weekday as i64 - week_start as i64).rem_euclid(7)
        }
    }

    let tz = now.timezone();
    let mut terms: Vec<&str> = value.split_whitespace().collect();
    if terms.is_empty() {
        return Err(OdooError::internal("Empty date value"));
    }

    // Find the starting point
    let mut dt = match terms.first() {
        Some(&"today") => {
            terms.remove(0);
            Dtd::Date(now.date_naive())
        }
        Some(&"now") => {
            terms.remove(0);
            Dtd::Dt(now)
        }
        _ => Dtd::Dt(now),
    };

    for term in terms {
        let invalid_term = || OdooError::internal(format!("Invalid term {term:?} in expression date: {value:?}"));
        let operator = term.chars().next().unwrap_or('\0');
        if operator != '+' && operator != '-' && operator != '=' || term.chars().count() < 3 {
            return Err(invalid_term());
        }

        // Weekday
        let dayname = &term[1..];
        if weekday_number(dayname).is_some() || dayname == "week_start" {
            let weekday = match weekday_number(dayname) {
                Some(weekday) => weekday,
                None => week_start,
            };
            let mut weekday_offset = (weekday as i64 - week_start as i64).rem_euclid(7) - dt.weekday_num(week_start);
            if operator == '+' || operator == '-' {
                if operator == '+' && weekday_offset < 0 {
                    weekday_offset += 7;
                } else if operator == '-' && weekday_offset > 0 {
                    weekday_offset -= 7;
                }
            } else if let Dtd::Dt(d) = &mut dt {
                // dt += TRUNCATE_TODAY, on the wall clock
                *d = localize_naive(TRUNCATE_TODAY.try_apply_to_datetime(d.naive_local()).ok_or_else(invalid_term)?, tz);
            }
            dt = match dt {
                Dtd::Date(d) => Dtd::Date(d + ChronoDuration::days(weekday_offset)),
                Dtd::Dt(d) => Dtd::Dt(add_wall(d, ChronoDuration::days(weekday_offset))),
            };
            continue;
        }

        // Operations on dates
        let unit = match term.chars().last().and_then(short_date_unit) {
            Some(unit) => unit,
            None => return Err(invalid_term()),
        };
        if unit == "hours" || unit == "minutes" || unit == "seconds" {
            if let Dtd::Date(d) = dt {
                // dt = datetime.combine(dt, time.min, tzinfo=env.tz)
                dt = Dtd::Dt(localize_naive(d.and_hms_opt(0, 0, 0).ok_or_else(invalid_term)?, tz));
            }
        }
        let number: i64 = match operator {
            '+' | '-' => term[..term.len() - 1].parse::<i64>(),
            _ => term[1..term.len() - 1].parse::<i64>(),
        }
        .map_err(|_| invalid_term())?;
        let mut unit = unit;
        if operator == '=' {
            // singular field name; '=Nw' is not supported (dateutil has no
            // absolute `week` field and raises)
            if unit == "weeks" {
                return Err(invalid_term());
            }
            unit = &unit[..unit.len() - 1];
            if let Dtd::Dt(d) = &mut dt {
                let truncate = truncate_unit(unit).ok_or_else(invalid_term)?;
                *d = localize_naive(truncate.try_apply_to_datetime(d.naive_local()).ok_or_else(invalid_term)?, tz);
            }
        }
        let delta = relative_delta_from_field(unit, number).ok_or_else(invalid_term)?;

        let updated = match dt {
            Dtd::Date(d) => {
                let applied = delta
                    .try_apply_to_datetime(d.and_hms_opt(0, 0, 0).ok_or_else(invalid_term)?)
                    .ok_or_else(invalid_term)?;
                Dtd::Date(applied.date())
            }
            Dtd::Dt(d) => {
                if unit == "hours" || unit == "minutes" || unit == "seconds" {
                    // dt = (dt.astimezone(UTC) + delta).astimezone(dt.tzinfo)
                    let utc = d.naive_utc();
                    let shifted = delta.try_apply_to_datetime(utc).ok_or_else(invalid_term)?;
                    Dtd::Dt(Utc.from_utc_datetime(&shifted).with_timezone(&tz))
                } else {
                    // dt += delta, wall clock
                    Dtd::Dt(localize_naive(delta.try_apply_to_datetime(d.naive_local()).ok_or_else(invalid_term)?, tz))
                }
            }
        };
        dt = updated;
    }

    // always return a naive date
    Ok(match dt {
        Dtd::Date(d) => DateOrDatetime::Date(d),
        Dtd::Dt(d) => DateOrDatetime::Datetime(d.with_timezone(&Utc).naive_utc()),
    })
}

/// `relativedelta(**{unit: number})` for the singular/plural field names used
/// by `parse_date`.
fn relative_delta_from_field(unit: &str, number: i64) -> Option<RelativeDelta> {
    match unit {
        "days" => Some(RelativeDelta::days(number)),
        "weeks" => Some(RelativeDelta::weeks(number)),
        "months" => Some(RelativeDelta::months(number)),
        "years" => Some(RelativeDelta::years(number)),
        "hours" => Some(RelativeDelta::hours(number)),
        "minutes" => Some(RelativeDelta::minutes(number)),
        "seconds" => Some(RelativeDelta::seconds(number)),
        // singular absolute fields
        "day" => (1..=31).contains(&number).then(|| RelativeDelta { day: Some(number as u32), ..Default::default() }),
        "month" => (1..=12).contains(&number).then(|| RelativeDelta { month: Some(number as u32), ..Default::default() }),
        "year" => Some(RelativeDelta { year: Some(number), ..Default::default() }),
        "hour" => (0..=23).contains(&number).then(|| RelativeDelta { hour: Some(number as u32), ..Default::default() }),
        "minute" => (0..=59).contains(&number).then(|| RelativeDelta { minute: Some(number as u32), ..Default::default() }),
        "second" => (0..=59).contains(&number).then(|| RelativeDelta { second: Some(number as u32), ..Default::default() }),
        _ => None,
    }
}

/// `dt + timedelta` on an aware datetime, the Python way: the wall clock
/// moves, the offset is recomputed at the new wall time (folding/gaps like
/// Python `fold=0`).
fn add_wall(dt: DateTime<Tz>, delta: ChronoDuration) -> DateTime<Tz> {
    let local = dt.naive_local() + delta;
    localize_naive(local, dt.timezone())
}

/// Port of `get_month` (date_utils.py:230): compute the month date range from
/// a date (set first and last day of month).
pub fn get_month<D: DateLike>(date: D) -> OdooResult<(D, D)> {
    let d = date.date_part();
    let last_day = days_in_month(d.year(), d.month());
    let first = date.with_ymd(d.year(), d.month(), 1).ok_or_else(invalid_date)?;
    let last = date.with_ymd(d.year(), d.month(), last_day).ok_or_else(invalid_date)?;
    Ok((first, last))
}

/// Port of `get_quarter_number` (date_utils.py:236): get the quarter from a
/// date (1-4).
pub fn get_quarter_number(date: NaiveDate) -> i64 {
    (date.month() as i64 - 1) / 3 + 1
}

/// Port of `get_quarter` (date_utils.py:241): compute the quarter date range
/// from a date (set first and last day of quarter).
pub fn get_quarter<D: DateLike>(date: D) -> OdooResult<(D, D)> {
    let d = date.date_part();
    let month_from = ((d.month() as i64 - 1) / 3 * 3 + 1) as u32;
    let date_from = date.with_ymd(d.year(), month_from, 1).ok_or_else(invalid_date)?;
    let from = date_from.date_part();
    let month_to = month_from + 2;
    let date_to = date_from
        .with_ymd(from.year(), month_to, days_in_month(from.year(), month_to))
        .ok_or_else(invalid_date)?;
    Ok((date_from, date_to))
}

fn invalid_date() -> OdooError {
    OdooError::internal("invalid date (Python would raise ValueError)")
}

/// Port of `get_fiscal_year` (date_utils.py:251): compute the fiscal year date
/// range from a date (first and last day of fiscal year). A fiscal year is the
/// period used by governments for accounting purposes and vary between
/// countries. By default, calling this method with only one parameter gives
/// the calendar year because the ending date of the fiscal year is set to the
/// YYYY-12-31 (Python defaults: `day=31, month=12`).
///
/// * `date`: a date belonging to the fiscal year
/// * `day`: the day of month the fiscal year ends
/// * `month`: the month of year the fiscal year ends
///
/// Returns the start and end dates of the fiscal year.
pub fn get_fiscal_year<D: DateLike>(date: D, day: u32, month: u32) -> OdooResult<(D, D)> {
    let fix_day = |year: i32, month: u32, day: u32| -> u32 {
        let max_day = days_in_month(year, month);
        if month == 2 && (day == 28 || day == max_day) {
            return max_day;
        }
        day.min(max_day)
    };

    let d = date.date_part();
    let date_to = date.with_ymd(d.year(), month, fix_day(d.year(), month, day)).ok_or_else(invalid_date)?;

    if d <= date_to.date_part() {
        let date_from = date_to
            .sub_relative(RelativeDelta::years(1))
            .ok_or_else(invalid_date)?;
        let from = date_from.date_part();
        let date_from = date_from
            .with_ymd(from.year(), from.month(), fix_day(from.year(), from.month(), from.day()))
            .ok_or_else(invalid_date)?;
        let date_from = date_from.add_relative(RelativeDelta::days(1)).ok_or_else(invalid_date)?;
        Ok((date_from, date_to))
    } else {
        let date_from = date_to.add_relative(RelativeDelta::days(1)).ok_or_else(invalid_date)?;
        let date_to = date_to.add_relative(RelativeDelta::years(1)).ok_or_else(invalid_date)?;
        let to = date_to.date_part();
        let date_to = date_to
            .with_ymd(to.year(), to.month(), fix_day(to.year(), to.month(), to.day()))
            .ok_or_else(invalid_date)?;
        Ok((date_from, date_to))
    }
}

/// Port of `get_timedelta` (date_utils.py:284): helper to get a
/// `relativedelta` object for the given quantity and interval unit.
pub fn get_timedelta(qty: i64, granularity: &str) -> OdooResult<RelativeDelta> {
    match granularity {
        "hour" => Ok(RelativeDelta::hours(qty)),
        "day" => Ok(RelativeDelta::days(qty)),
        "week" => Ok(RelativeDelta::weeks(qty)),
        "month" => Ok(RelativeDelta::months(qty)),
        "year" => Ok(RelativeDelta::years(qty)),
        // the Python switch lookup raises KeyError
        _ => Err(OdooError::internal(format!("{granularity:?}"))),
    }
}

/// Python's `D = TypeVar('D', date, datetime)`: the operations
/// `get_month`/`get_quarter`/`get_fiscal_year`/`start_of`/`end_of` are generic
/// over this trait, implemented for `NaiveDate` and `NaiveDateTime`.
pub trait DateLike: Copy + Ord + private_date_like::Sealed {
    /// `value.replace(year=.., month=.., day=..)`.
    fn with_ymd(self, year: i32, month: u32, day: u32) -> Option<Self>;
    /// The date part of the value.
    fn date_part(self) -> NaiveDate;
    /// The time part of the value (midnight for a date).
    fn time_part(self) -> NaiveTime;
    /// Build a value from a date and a time.
    fn from_date_and_time(date: NaiveDate, time: NaiveTime) -> Option<Self>;
    /// `value + relativedelta` — `None` when the delta turns a date into a
    /// datetime (Python returns a datetime there; use [`DateOrDatetime`]) or
    /// when the result is out of range.
    fn add_relative(self, delta: RelativeDelta) -> Option<Self>;
    /// `value - relativedelta`.
    fn sub_relative(self, delta: RelativeDelta) -> Option<Self>;
    /// Whether the value is a datetime.
    fn is_datetime(self) -> bool;
}

mod private_date_like {
    pub trait Sealed {}
    impl Sealed for chrono::NaiveDate {}
    impl Sealed for chrono::NaiveDateTime {}
}

impl DateLike for NaiveDate {
    fn with_ymd(self, year: i32, month: u32, day: u32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(year, month, day)
    }
    fn date_part(self) -> NaiveDate {
        self
    }
    fn time_part(self) -> NaiveTime {
        NaiveTime::MIN
    }
    fn from_date_and_time(date: NaiveDate, _time: NaiveTime) -> Option<NaiveDate> {
        Some(date)
    }
    fn add_relative(self, delta: RelativeDelta) -> Option<NaiveDate> {
        match delta.apply_to_date(self) {
            DateOrDatetime::Date(d) => Some(d),
            DateOrDatetime::Datetime(_) => None,
        }
    }
    fn sub_relative(self, delta: RelativeDelta) -> Option<NaiveDate> {
        self.add_relative(-delta)
    }
    fn is_datetime(self) -> bool {
        false
    }
}

impl DateLike for NaiveDateTime {
    fn with_ymd(self, year: i32, month: u32, day: u32) -> Option<NaiveDateTime> {
        NaiveDate::from_ymd_opt(year, month, day).map(|date| date.and_time(self.time()))
    }
    fn date_part(self) -> NaiveDate {
        self.date()
    }
    fn time_part(self) -> NaiveTime {
        self.time()
    }
    fn from_date_and_time(date: NaiveDate, time: NaiveTime) -> Option<NaiveDateTime> {
        Some(date.and_time(time))
    }
    fn add_relative(self, delta: RelativeDelta) -> Option<NaiveDateTime> {
        delta.try_apply_to_datetime(self)
    }
    fn sub_relative(self, delta: RelativeDelta) -> Option<NaiveDateTime> {
        (-delta).try_apply_to_datetime(self)
    }
    fn is_datetime(self) -> bool {
        true
    }
}

/// Port of `start_of` (date_utils.py:300): get start of a time period from a
/// date or a datetime.
///
/// * `value`: initial date or datetime.
/// * `granularity`: type of period in string, can be year, quarter, month,
///   week, day or hour.
///
/// Returns a date/datetime object corresponding to the start of the specified
/// period.
pub fn start_of<D: DateLike>(value: D, granularity: &str) -> OdooResult<D> {
    let is_datetime = value.is_datetime();
    let d = value.date_part();
    if granularity == "hour" {
        if !is_datetime {
            return Err(OdooError::internal(format!(
                "Granularity must be year, quarter, month, week or day for value {d}"
            )));
        }
        let hour = value.time_part().hour();
        return D::from_date_and_time(d, NaiveTime::from_hms_opt(hour, 0, 0).expect("valid hour"))
            .ok_or_else(invalid_date);
    }
    let result = match granularity {
        "year" => value.with_ymd(d.year(), 1, 1),
        // Q1 = Jan 1st, Q2 = Apr 1st, Q3 = Jul 1st, Q4 = Oct 1st
        "quarter" => Some(get_quarter(value)?.0),
        "month" => value.with_ymd(d.year(), d.month(), 1),
        // `calendar.weekday` uses ISO8601 for start of week reference, this
        // means that by default MONDAY is the first day of the week and SUNDAY
        // is the last.
        "week" => value.sub_relative(RelativeDelta::days(d.weekday().num_days_from_monday() as i64)),
        "day" => Some(value),
        _ => {
            return Err(if is_datetime {
                OdooError::internal(format!(
                    "Granularity must be year, quarter, month, week, day or hour for value {d}"
                ))
            } else {
                OdooError::internal(format!(
                    "Granularity must be year, quarter, month, week or day for value {d}"
                ))
            })
        }
    };
    let result = result.ok_or_else(invalid_date)?;
    Ok(if is_datetime {
        let rd = result.date_part();
        D::from_date_and_time(rd, NaiveTime::MIN).ok_or_else(invalid_date)?
    } else {
        result
    })
}

/// Port of `end_of` (date_utils.py:339): get end of a time period from a date
/// or a datetime.
///
/// * `value`: initial date or datetime.
/// * `granularity`: type of period in string, can be year, quarter, month,
///   week, day or hour.
///
/// Returns a date/datetime object corresponding to the end of the specified
/// period.
pub fn end_of<D: DateLike>(value: D, granularity: &str) -> OdooResult<D> {
    let is_datetime = value.is_datetime();
    let d = value.date_part();
    if granularity == "hour" {
        if !is_datetime {
            return Err(OdooError::internal(format!(
                "Granularity must be year, quarter, month, week or day for value {d}"
            )));
        }
        let hour = value.time_part().hour();
        let time = NaiveTime::from_hms_micro_opt(hour, 59, 59, 999_999).expect("valid time");
        return D::from_date_and_time(d, time).ok_or_else(invalid_date);
    }
    let result = match granularity {
        "year" => value.with_ymd(d.year(), 12, 31),
        // Q1 = Mar 31st, Q2 = Jun 30th, Q3 = Sep 30th, Q4 = Dec 31st
        "quarter" => Some(get_quarter(value)?.1),
        "month" => value.add_relative(RelativeDelta { months: 1, days: -1, day: Some(1), ..Default::default() }),
        "week" => value.add_relative(RelativeDelta::days(6 - d.weekday().num_days_from_monday() as i64)),
        "day" => Some(value),
        _ => {
            return Err(if is_datetime {
                OdooError::internal(format!(
                    "Granularity must be year, quarter, month, week, day or hour for value {d}"
                ))
            } else {
                OdooError::internal(format!(
                    "Granularity must be year, quarter, month, week or day for value {d}"
                ))
            })
        }
    };
    let result = result.ok_or_else(invalid_date)?;
    Ok(if is_datetime {
        let rd = result.date_part();
        D::from_date_and_time(rd, time_max()).ok_or_else(invalid_date)?
    } else {
        result
    })
}

/// Port of `add` (date_utils.py:378): return the sum of `value` and a
/// `relativedelta` (built by the caller, like the Python *args/**kwargs).
///
/// Like Python, a delta with time components added to a *date* yields a
/// datetime; since the generic `D` cannot change type, that case returns an
/// error — use [`RelativeDelta::apply_to_date`] with [`DateOrDatetime`] for it.
pub fn add<D: DateLike>(value: D, delta: RelativeDelta) -> OdooResult<D> {
    value.add_relative(delta.clone()).ok_or_else(|| {
        OdooError::internal(format!("add({}, {}): out of range", value.date_part(), delta))
    })
}

/// Port of `subtract` (date_utils.py:390): return the difference between
/// `value` and a `relativedelta`.
pub fn subtract<D: DateLike>(value: D, delta: RelativeDelta) -> OdooResult<D> {
    value.sub_relative(delta.clone()).ok_or_else(|| {
        OdooError::internal(format!("subtract({}, {}): out of range", value.date_part(), delta))
    })
}

/// Port of `date_range` (date_utils.py:402): date range with a step interval.
/// Python returns a generator (its argument validation happens on the first
/// iteration); here the values are collected eagerly. Timezone-aware datetimes
/// are not part of the value model, so only the naive branches are ported:
/// both bounds must be of the same kind.
pub fn date_range(
    start: DateOrDatetime,
    end: DateOrDatetime,
    step: RelativeDelta,
) -> OdooResult<Vec<DateOrDatetime>> {
    match (start, end) {
        (DateOrDatetime::Date(start), DateOrDatetime::Date(end)) => {
            if matches!(start + &step, DateOrDatetime::Datetime(_)) {
                return Err(OdooError::internal("the step interval must add only entire days"));
            }
            date_range_impl(start, end, step, DateOrDatetime::Date)
        }
        (DateOrDatetime::Datetime(start), DateOrDatetime::Datetime(end)) => {
            date_range_impl(start, end, step, DateOrDatetime::Datetime)
        }
        _ => Err(OdooError::internal("start/end should be both date or both datetime type")),
    }
}

fn date_range_impl<D: DateLike>(
    start: D,
    end: D,
    step: RelativeDelta,
    wrap: fn(D) -> DateOrDatetime,
) -> OdooResult<Vec<DateOrDatetime>> {
    if start > end {
        return Err(OdooError::internal("start > end, start date must be before end"));
    }
    if start >= start.add_relative(step.clone()).ok_or_else(invalid_date)? {
        return Err(OdooError::internal("Looks like step is null or negative"));
    }
    let mut out = Vec::new();
    let mut index = 0i64;
    loop {
        let value = start.add_relative(&step * index).ok_or_else(invalid_date)?;
        if value > end {
            break;
        }
        out.push(wrap(value));
        index += 1;
    }
    Ok(out)
}

impl std::ops::Mul<i64> for &RelativeDelta {
    type Output = RelativeDelta;
    fn mul(self, rhs: i64) -> RelativeDelta {
        self.clone() * rhs
    }
}

/// Port of `sum_intervals` (date_utils.py:451): sum the intervals duration
/// (unit: hour). Python ignores any tuple elements beyond the first two; here
/// the intervals are `(start, stop)` pairs.
pub fn sum_intervals(intervals: impl IntoIterator<Item = (NaiveDateTime, NaiveDateTime)>) -> f64 {
    intervals
        .into_iter()
        .map(|(start, stop)| (stop - start).num_microseconds().unwrap_or(i64::MAX) as f64 / 1_000_000.0 / 3600.0)
        .sum()
}

/// The locale information used by `weeknumber`/`weekstart`/`weekend` (Python:
/// `babel.Locale`; only the weekday fields are needed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locale {
    /// 0 = Monday … 6 = Sunday
    pub first_week_day: u32,
    /// the minimum number of days a week needs for it to count as the year's
    /// first week (ISO: 4)
    pub min_week_days: u32,
}

/// Port of `weeknumber` (date_utils.py:459): compute the year and week number
/// of `date`. The week number is 1-indexed (so the first week is week number
/// 1).
///
/// For ISO locales (first day of week = monday, min week days = 4) the concept
/// is clear and the ISO calendar is used directly. For other locales,
/// non-split first-day-of-year is implemented: the first week of the year is
/// the one which contains the first day of the year (taking first day of week
/// in account), and the days of the previous year which are part of that week
/// are considered to be in the next year for calendaring purposes. That is,
/// December 27, 2015 is in the first week of 2016.
///
/// * `first_week_day`: optional override for the first day of the week
///   (0 = Monday, ..., 6 = Sunday); when `None`, derived from the locale.
pub fn weeknumber(locale: &Locale, date: NaiveDate, first_week_day: Option<u32>) -> OdooResult<(i32, u32)> {
    let first_week_day = first_week_day.unwrap_or(locale.first_week_day);
    if first_week_day == 0 && locale.min_week_days == 4 {
        // woohoo nothing to do
        let iso = date.iso_week();
        return Ok((iso.year(), iso.week()));
    }

    let delta = RelativeDelta { weekday: Some(WEEKDAYS[first_week_day as usize].with_n(-1)), ..Default::default() };
    // first find the first day of the first week of the next year, if the
    // reference date is after that then it must be in the first week of the
    // next year, remove this if we decide to implement split weeks instead
    let fdny = date_plus(naive_replace(date.year() + 1, 1, 1)?, &delta);
    if date >= fdny {
        return Ok((date.year() + 1, 1));
    }

    // otherwise get the number of periods of 7 days between the first day of
    // the first week and the reference
    let fdow = date_plus(naive_replace(date.year(), 1, 1)?, &delta);
    let doy = (date - fdow).num_days();
    Ok((date.year(), (doy / 7 + 1) as u32))
}

/// Port of `weekstart` (date_utils.py:503): return the first weekday of the
/// week containing `day`. If `day` is already that weekday, it is returned
/// unchanged. Otherwise, it is shifted back to the most recent such weekday.
///
/// Examples (week starts Sunday):
///   - weekstart of Sat 30 Aug -> Sun 24 Aug
///   - weekstart of Sat 23 Aug -> Sun 17 Aug
pub fn weekstart(locale: &Locale, date: NaiveDate) -> OdooResult<NaiveDate> {
    let delta = RelativeDelta {
        weekday: Some(WEEKDAYS[locale.first_week_day as usize].with_n(-1)),
        ..Default::default()
    };
    Ok(date_plus(date, &delta))
}

/// Port of `weekend` (date_utils.py:517): return the last weekday of the week
/// containing `day`. If `day` is already that weekday, it is returned
/// unchanged. Otherwise, it is shifted forward to the next such weekday.
///
/// Examples (week starts Sunday, so week ends Saturday):
///   - weekend of Sun 24 Aug -> Sat 30 Aug
///   - weekend of Sat 30 Aug -> Sat 30 Aug
pub fn weekend(locale: &Locale, date: NaiveDate) -> OdooResult<NaiveDate> {
    let start = weekstart(locale, date)?;
    Ok(date_plus(start, &RelativeDelta::days(6)))
}

/// `date.replace(year=.., month=.., day=..)` on a `NaiveDate`.
fn naive_replace(year: i32, month: u32, day: u32) -> OdooResult<NaiveDate> {
    NaiveDate::from_ymd_opt(year, month, day)
        .ok_or_else(|| OdooError::internal(format!("invalid date {year}-{month}-{day}")))
}

/// `date + relativedelta` where the delta is known to be date-only.
fn date_plus(date: NaiveDate, delta: &RelativeDelta) -> NaiveDate {
    match date + delta {
        DateOrDatetime::Date(d) => d,
        DateOrDatetime::Datetime(_) => {
            unreachable!("date_plus: the relativedelta has no time components")
        }
    }
}

/// Port of `convert_timezone` (date_utils.py:531): convert a naive date to
/// another timezone, that initial timezone used to generate the date.
///
/// * `utc_naive_datetime`: utc date without tzinfo (like Python, the naive
///   value is treated as UTC)
/// * `tz_from`: timezone used to obtained `utc_naive_datetime`
/// * `tz_to`: timezone in which we want the date
///
/// Returns a datetime converted into tz_to without tzinfo.
pub fn convert_timezone(utc_naive_datetime: NaiveDateTime, tz_from: Tz, tz_to: Tz) -> NaiveDateTime {
    // utc_naive_datetime.astimezone(tz_from).replace(tzinfo=None)
    let naive_datetime_from = Utc.from_utc_datetime(&utc_naive_datetime).with_timezone(&tz_from).naive_local();
    // naive_datetime_from.replace(tzinfo=tz_to).astimezone(UTC).replace(tzinfo=None)
    let aware_datetime_to = localize_naive(naive_datetime_from, tz_to);
    aware_datetime_to.with_timezone(&Utc).naive_utc()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::Europe::Paris;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn dt(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, mi, s).unwrap()
    }

    fn utc_now(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Tz> {
        use chrono_tz::UTC;
        Utc.from_utc_datetime(&dt(y, m, d, h, mi, s)).with_timezone(&UTC)
    }

    #[test]
    fn float_to_time_examples() {
        assert_eq!(float_to_time(16.0).unwrap(), NaiveTime::from_hms_opt(16, 0, 0).unwrap());
        assert_eq!(float_to_time(8.5).unwrap(), NaiveTime::from_hms_opt(8, 30, 0).unwrap());
        // 16.9959 hours gives 59.75 -> 60 minutes, carried into the hour
        assert_eq!(float_to_time(16.9959).unwrap(), NaiveTime::from_hms_opt(17, 0, 0).unwrap());
        assert_eq!(float_to_time(24.0).unwrap(), time_max());
        assert_eq!(float_to_time(23.999999).unwrap(), time_max());
        // Python time(25, 30) → ValueError
        assert!(float_to_time(25.5).is_err());
        assert!(float_to_time(-1.5).is_err());
    }

    #[test]
    fn time_to_float_examples() {
        assert_eq!(time_to_float(NaiveTime::from_hms_opt(8, 30, 0).unwrap().into()), 8.5);
        assert_eq!(time_to_float(time_max().into()), 24.0);
        assert_eq!(time_to_float(odoo::TimeDelta::from_seconds_f64(5400.0).into()), 1.5);
        let with_us = NaiveTime::from_hms_micro_opt(1, 0, 0, 500_000).unwrap();
        // 1 hour, 0 minutes, 0.5 seconds
        assert_eq!(time_to_float(with_us.into()), 1.000138888888889);
    }

    #[test]
    fn all_timezones_is_sorted_and_populated() {
        let tzs = all_timezones();
        assert!(tzs.len() > 400);
        assert!(tzs.windows(2).all(|w| w[0] <= w[1]));
        assert!(tzs.iter().any(|tz| tz == "Europe/Paris"));
        assert!(tzs.iter().any(|tz| tz == "UTC"));
    }

    #[test]
    fn parse_iso_date_examples() {
        assert_eq!(parse_iso_date("2026-01-02").unwrap(), DateOrDatetime::Date(date(2026, 1, 2)));
        assert_eq!(parse_iso_date("20260102").unwrap(), DateOrDatetime::Date(date(2026, 1, 2)));
        assert_eq!(parse_iso_date("2026-01-02T03:04:05").unwrap(), DateOrDatetime::Datetime(dt(2026, 1, 2, 3, 4, 5)));
        assert_eq!(
            parse_iso_date("2026-01-02 03:04:05.5").unwrap(),
            DateOrDatetime::Datetime(NaiveDate::from_ymd_opt(2026, 1, 2).unwrap().and_hms_micro_opt(3, 4, 5, 500_000).unwrap())
        );
        assert_eq!(parse_iso_date("2026-01-02T03:04").unwrap(), DateOrDatetime::Datetime(dt(2026, 1, 2, 3, 4, 0)));
        // a timezone is rejected
        assert!(parse_iso_date("2026-01-02T03:04:05+02:00").is_err());
        assert!(parse_iso_date("2026-01-02T03:04:05Z").is_err());
        assert!(parse_iso_date("invalid").is_err());
        assert!(parse_iso_date("2026-13-02").is_err());
    }

    #[test]
    fn parse_date_iso_and_absolute() {
        let now = utc_now(2026, 12, 21, 12, 0, 0);
        // ISO form (starts with \d+-)
        assert_eq!(parse_date("2026-01-02", now, 0).unwrap(), DateOrDatetime::Date(date(2026, 1, 2)));
        assert!(parse_date("2026-01-02T03:04:05+02:00", now, 0).is_err());
        // Empty date value
        assert!(parse_date("   ", now, 0).is_err());
        assert!(parse_date("nonsense term", now, 0).is_err());

        // "=1d" sets first day of month at midnight
        assert_eq!(
            parse_date("=1d", now, 0).unwrap(),
            DateOrDatetime::Datetime(dt(2026, 12, 1, 0, 0, 0))
        );
        // "=6m" sets June and resets to midnight (the day itself is kept)
        assert_eq!(
            parse_date("=6m", now, 0).unwrap(),
            DateOrDatetime::Datetime(dt(2026, 6, 21, 0, 0, 0))
        );
        // "=3H" sets time to 3:00:00
        assert_eq!(
            parse_date("=3H", now, 0).unwrap(),
            DateOrDatetime::Datetime(dt(2026, 12, 21, 3, 0, 0))
        );
    }

    #[test]
    fn parse_date_relative_terms() {
        let now = utc_now(2026, 12, 21, 12, 0, 0);
        // "+3d" adds 3 days
        assert_eq!(parse_date("+3d", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2026, 12, 24, 12, 0, 0)));
        // "-1m" subtracts one month
        assert_eq!(parse_date("-1m", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2026, 11, 21, 12, 0, 0)));
        // "+1H" adds one hour through UTC
        assert_eq!(parse_date("+1H", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2026, 12, 21, 13, 0, 0)));
        // "+2w" adds two weeks
        assert_eq!(parse_date("+2w", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2027, 1, 4, 12, 0, 0)));
        // "today" starts from a date
        assert_eq!(parse_date("today +3d", now, 0).unwrap(), DateOrDatetime::Date(date(2026, 12, 24)));
        assert_eq!(parse_date("today", now, 0).unwrap(), DateOrDatetime::Date(date(2026, 12, 21)));
        assert_eq!(parse_date("now", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2026, 12, 21, 12, 0, 0)));
        // several offsets
        assert_eq!(parse_date("today +1m -3d", now, 0).unwrap(), DateOrDatetime::Date(date(2027, 1, 18)));
        // invalid terms
        assert!(parse_date("today +3x", now, 0).is_err());
        assert!(parse_date("today +3", now, 0).is_err());
        assert!(parse_date("today ab", now, 0).is_err());
        assert!(parse_date("today =1w", now, 0).is_err()); // '=Nw' is not supported
        assert!(parse_date("today =45d", now, 0).is_err()); // day out of range
        assert!(parse_date("today =25H", now, 0).is_err()); // hour out of range
    }

    #[test]
    fn parse_date_weekdays() {
        let now = utc_now(2026, 12, 21, 12, 0, 0); // Monday
        // "=tuesday" sets to Tuesday of the current week at midnight
        assert_eq!(parse_date("=tuesday", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2026, 12, 22, 0, 0, 0)));
        // "+monday" goes to next Monday (no change if we are on Monday)
        assert_eq!(parse_date("+monday", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2026, 12, 21, 12, 0, 0)));
        assert_eq!(parse_date("+monday", utc_now(2026, 12, 22, 12, 0, 0), 0).unwrap(),
            DateOrDatetime::Datetime(dt(2026, 12, 28, 12, 0, 0)));
        // "-friday" goes back to last Friday
        assert_eq!(parse_date("-friday", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2026, 12, 18, 12, 0, 0)));
        // "=week_start" with a Sunday-first week (week_start=6, 0-based)
        assert_eq!(parse_date("=week_start", now, 6).unwrap(), DateOrDatetime::Datetime(dt(2026, 12, 20, 0, 0, 0)));
        // "=week_start" with the ISO week (week_start=0)
        assert_eq!(parse_date("=week_start", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2026, 12, 21, 0, 0, 0)));
        // weekday on a "today" start works on the date
        assert_eq!(parse_date("today =tuesday", now, 0).unwrap(), DateOrDatetime::Date(date(2026, 12, 22)));
    }

    #[test]
    fn parse_date_with_a_real_timezone() {
        // 2026-12-21 23:30 UTC == 2026-12-22 00:30 in Paris (+01)
        let now = Utc.from_utc_datetime(&dt(2026, 12, 21, 23, 30, 0)).with_timezone(&Paris);
        // "today" is the Paris date, December 22
        assert_eq!(parse_date("today", now, 0).unwrap(), DateOrDatetime::Date(date(2026, 12, 22)));
        // "+3H" goes through UTC and comes back to Paris (naive UTC result)
        assert_eq!(parse_date("+3H", now, 0).unwrap(), DateOrDatetime::Datetime(dt(2026, 12, 22, 2, 30, 0)));
    }

    #[test]
    fn get_month_examples() {
        assert_eq!(get_month(date(2026, 2, 10)).unwrap(), (date(2026, 2, 1), date(2026, 2, 28)));
        assert_eq!(get_month(date(2024, 2, 10)).unwrap(), (date(2024, 2, 1), date(2024, 2, 29)));
        assert_eq!(get_month(date(2026, 7, 31)).unwrap(), (date(2026, 7, 1), date(2026, 7, 31)));
        // a datetime keeps its time
        assert_eq!(
            get_month(dt(2026, 2, 10, 8, 30, 0)).unwrap(),
            (dt(2026, 2, 1, 8, 30, 0), dt(2026, 2, 28, 8, 30, 0))
        );
    }

    #[test]
    fn get_quarter_examples() {
        assert_eq!(get_quarter_number(date(2026, 1, 15)), 1);
        assert_eq!(get_quarter_number(date(2026, 3, 31)), 1);
        assert_eq!(get_quarter_number(date(2026, 4, 1)), 2);
        assert_eq!(get_quarter_number(date(2026, 12, 1)), 4);
        assert_eq!(get_quarter(date(2026, 5, 10)).unwrap(), (date(2026, 4, 1), date(2026, 6, 30)));
        assert_eq!(get_quarter(date(2026, 1, 1)).unwrap(), (date(2026, 1, 1), date(2026, 3, 31)));
        assert_eq!(get_quarter(dt(2026, 11, 2, 9, 0, 0)).unwrap(), (dt(2026, 10, 1, 9, 0, 0), dt(2026, 12, 31, 9, 0, 0)));
    }

    #[test]
    fn get_fiscal_year_examples() {
        // default day=31 month=12: the calendar year
        assert_eq!(get_fiscal_year(date(2026, 5, 10), 31, 12).unwrap(), (date(2026, 1, 1), date(2026, 12, 31)));
        // a fiscal year ending March 31st: 2026-05-10 belongs to FY2026-04-01..2027-03-31
        assert_eq!(get_fiscal_year(date(2026, 5, 10), 31, 3).unwrap(), (date(2026, 4, 1), date(2027, 3, 31)));
        // February-ending fiscal year over a leap year
        assert_eq!(get_fiscal_year(date(2024, 3, 15), 29, 2).unwrap(), (date(2024, 3, 1), date(2025, 2, 28)));
        // on the boundary date itself
        assert_eq!(get_fiscal_year(date(2025, 12, 31), 31, 12).unwrap(), (date(2025, 1, 1), date(2025, 12, 31)));
        // datetimes keep their time
        assert_eq!(
            get_fiscal_year(dt(2026, 5, 10, 6, 0, 0), 31, 12).unwrap(),
            (dt(2026, 1, 1, 6, 0, 0), dt(2026, 12, 31, 6, 0, 0))
        );
    }

    #[test]
    fn get_timedelta_examples() {
        assert_eq!(get_timedelta(3, "hour").unwrap(), RelativeDelta::hours(3));
        assert_eq!(get_timedelta(2, "week").unwrap(), RelativeDelta::weeks(2));
        assert_eq!(get_timedelta(1, "month").unwrap(), RelativeDelta::months(1));
        assert!(get_timedelta(1, "fortnight").is_err());
    }

    #[test]
    fn start_of_end_of_examples() {
        let d = date(2026, 5, 10); // a Sunday
        let t = dt(2026, 5, 10, 13, 45, 22);
        assert_eq!(start_of(d, "year").unwrap(), date(2026, 1, 1));
        assert_eq!(end_of(d, "year").unwrap(), date(2026, 12, 31));
        assert_eq!(start_of(d, "quarter").unwrap(), date(2026, 4, 1));
        assert_eq!(end_of(d, "quarter").unwrap(), date(2026, 6, 30));
        assert_eq!(start_of(d, "month").unwrap(), date(2026, 5, 1));
        assert_eq!(end_of(d, "month").unwrap(), date(2026, 5, 31));
        // weeks start on Monday (ISO)
        assert_eq!(start_of(d, "week").unwrap(), date(2026, 5, 4));
        assert_eq!(end_of(d, "week").unwrap(), date(2026, 5, 10));
        assert_eq!(start_of(d, "day").unwrap(), d);
        assert_eq!(end_of(d, "day").unwrap(), d);
        assert_eq!(start_of(t, "hour").unwrap(), dt(2026, 5, 10, 13, 0, 0));
        assert_eq!(end_of(t, "hour").unwrap(), NaiveDate::from_ymd_opt(2026, 5, 10).unwrap()
            .and_hms_micro_opt(13, 59, 59, 999_999).unwrap());
        assert_eq!(start_of(t, "month").unwrap(), dt(2026, 5, 1, 0, 0, 0));
        assert_eq!(end_of(t, "month").unwrap(), NaiveDate::from_ymd_opt(2026, 5, 31).unwrap()
            .and_hms_micro_opt(23, 59, 59, 999_999).unwrap());
        // a date has no 'hour' granularity
        assert!(start_of(d, "hour").is_err());
        assert!(end_of(d, "hour").is_err());
        assert!(start_of(d, "decade").is_err());
        assert!(start_of(t, "decade").is_err());
    }

    #[test]
    fn add_subtract_examples() {
        assert_eq!(add(date(2026, 1, 31), RelativeDelta::months(1)).unwrap(), date(2026, 2, 28));
        assert_eq!(add(date(2026, 3, 31), RelativeDelta::months(-1)).unwrap(), date(2026, 2, 28));
        assert_eq!(subtract(date(2026, 3, 31), RelativeDelta::months(1)).unwrap(), date(2026, 2, 28));
        assert_eq!(add(dt(2026, 1, 1, 12, 0, 0), RelativeDelta::days(2)).unwrap(), dt(2026, 1, 3, 12, 0, 0));
        assert_eq!(subtract(dt(2026, 1, 3, 12, 0, 0), RelativeDelta::days(2)).unwrap(), dt(2026, 1, 1, 12, 0, 0));
    }

    #[test]
    fn date_range_examples() {
        let got = date_range(
            DateOrDatetime::Date(date(2026, 1, 1)),
            DateOrDatetime::Date(date(2026, 3, 31)),
            RelativeDelta::months(1),
        )
        .unwrap();
        assert_eq!(got, vec![
            DateOrDatetime::Date(date(2026, 1, 1)),
            DateOrDatetime::Date(date(2026, 2, 1)),
            DateOrDatetime::Date(date(2026, 3, 1)),
        ]);
        let got = date_range(
            DateOrDatetime::Date(date(2026, 1, 1)),
            DateOrDatetime::Date(date(2026, 3, 1)),
            RelativeDelta::days(20),
        )
        .unwrap();
        assert_eq!(got, vec![
            DateOrDatetime::Date(date(2026, 1, 1)),
            DateOrDatetime::Date(date(2026, 1, 21)),
            DateOrDatetime::Date(date(2026, 2, 10)),
        ]);
        // datetimes
        let got = date_range(
            DateOrDatetime::Datetime(dt(2026, 1, 1, 8, 0, 0)),
            DateOrDatetime::Datetime(dt(2026, 1, 3, 8, 0, 0)),
            RelativeDelta::days(1),
        )
        .unwrap();
        assert_eq!(got, vec![
            DateOrDatetime::Datetime(dt(2026, 1, 1, 8, 0, 0)),
            DateOrDatetime::Datetime(dt(2026, 1, 2, 8, 0, 0)),
            DateOrDatetime::Datetime(dt(2026, 1, 3, 8, 0, 0)),
        ]);
        // validation errors
        assert!(date_range(
            DateOrDatetime::Date(date(2026, 3, 1)),
            DateOrDatetime::Date(date(2026, 1, 1)),
            RelativeDelta::months(1),
        )
        .is_err());
        assert!(date_range(
            DateOrDatetime::Date(date(2026, 1, 1)),
            DateOrDatetime::Date(date(2026, 3, 1)),
            RelativeDelta::days(0),
        )
        .is_err());
        assert!(date_range(
            DateOrDatetime::Date(date(2026, 1, 1)),
            DateOrDatetime::Date(date(2026, 3, 1)),
            RelativeDelta::months(-1),
        )
        .is_err());
        assert!(date_range(
            DateOrDatetime::Date(date(2026, 1, 1)),
            DateOrDatetime::Datetime(dt(2026, 1, 2, 0, 0, 0)),
            RelativeDelta::days(1),
        )
        .is_err());
        // a step with time components is not "entire days"
        assert!(date_range(
            DateOrDatetime::Date(date(2026, 1, 1)),
            DateOrDatetime::Date(date(2026, 3, 1)),
            RelativeDelta::hours(5),
        )
        .is_err());
    }

    #[test]
    fn sum_intervals_examples() {
        let got = sum_intervals(vec![(dt(2026, 1, 1, 8, 0, 0), dt(2026, 1, 1, 10, 30, 0)), (dt(2026, 1, 1, 9, 0, 0), dt(2026, 1, 1, 9, 15, 0))]);
        assert_eq!(got, 2.75);
        assert_eq!(sum_intervals(Vec::<(NaiveDateTime, NaiveDateTime)>::new()), 0.0);
    }

    #[test]
    fn weeknumber_examples() {
        let iso = Locale { first_week_day: 0, min_week_days: 4 };
        // ISO locale: the stdlib implementation
        assert_eq!(weeknumber(&iso, date(2026, 1, 1), None).unwrap(), (2026, 1));
        assert_eq!(weeknumber(&iso, date(2026, 12, 21), None).unwrap(), (2026, 52));
        // first_week_day override
        assert_eq!(weeknumber(&iso, date(2026, 1, 1), Some(0)).unwrap(), (2026, 1));
        // Sunday-first locale: December 27, 2015 is in the first week of 2016
        let sunday = Locale { first_week_day: 6, min_week_days: 1 };
        assert_eq!(weeknumber(&sunday, date(2015, 12, 27), None).unwrap(), (2016, 1));
        assert_eq!(weeknumber(&sunday, date(2015, 12, 26), None).unwrap(), (2015, 52));
        assert_eq!(weeknumber(&sunday, date(2026, 1, 1), None).unwrap(), (2026, 1));
    }

    #[test]
    fn weekstart_weekend_examples() {
        // week starts Sunday
        let locale = Locale { first_week_day: 6, min_week_days: 1 };
        assert_eq!(weekstart(&locale, date(2025, 8, 30)).unwrap(), date(2025, 8, 24));
        assert_eq!(weekstart(&locale, date(2025, 8, 23)).unwrap(), date(2025, 8, 17));
        // already that weekday: unchanged
        assert_eq!(weekstart(&locale, date(2025, 8, 24)).unwrap(), date(2025, 8, 24));
        assert_eq!(weekend(&locale, date(2025, 8, 24)).unwrap(), date(2025, 8, 30));
        assert_eq!(weekend(&locale, date(2025, 8, 30)).unwrap(), date(2025, 8, 30));
        // ISO weeks (Monday-Sunday)
        let iso = Locale { first_week_day: 0, min_week_days: 4 };
        assert_eq!(weekstart(&iso, date(2026, 5, 10)).unwrap(), date(2026, 5, 4));
        assert_eq!(weekend(&iso, date(2026, 5, 10)).unwrap(), date(2026, 5, 10));
    }

    #[test]
    fn convert_timezone_examples() {
        // 2026-01-01 12:00 UTC is 13:00 in Paris (+01); converted back to UTC:
        // 12:00 seen from Paris becomes 11:00 UTC
        assert_eq!(convert_timezone(dt(2026, 1, 1, 12, 0, 0), chrono_tz::UTC, Paris), dt(2026, 1, 1, 11, 0, 0));
        assert_eq!(convert_timezone(dt(2026, 1, 1, 11, 0, 0), Paris, chrono_tz::UTC), dt(2026, 1, 1, 12, 0, 0));
        // summer: 2026-07-01 12:00 UTC is 14:00 in Paris (+02)
        assert_eq!(convert_timezone(dt(2026, 7, 1, 12, 0, 0), chrono_tz::UTC, Paris), dt(2026, 7, 1, 10, 0, 0));
    }

    #[test]
    fn localized_and_to_timezone() {
        let localized = localized(dt(2026, 1, 1, 12, 0, 0));
        assert_eq!(localized.naive_utc(), dt(2026, 1, 1, 12, 0, 0));
        let to_paris = to_timezone(Some(Paris));
        assert_eq!(to_paris(dt(2026, 1, 1, 12, 0, 0)), dt(2026, 1, 1, 13, 0, 0));
        let to_none = to_timezone(None);
        assert_eq!(to_none(dt(2026, 1, 1, 12, 0, 0)), dt(2026, 1, 1, 12, 0, 0));
    }
}
