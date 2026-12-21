//! `RelativeDelta` — the port of `dateutil.relativedelta.relativedelta` as it
//! is used by `odoo/tools/date_utils.py` (unit: tools-d).
//!
//! Implemented core semantics (the kwargs form of dateutil; the two-argument
//! difference form `relativedelta(dt1, dt2)` is not ported — nothing in
//! `date_utils.py` uses it):
//!
//! * relative fields `years/months/days/leapdays/hours/minutes/seconds/
//!   microseconds` — `weeks` are folded into `days` at construction like
//!   dateutil does;
//! * absolute fields `year/month/day/hour/minute/second/microsecond`;
//! * month-end clipping (`min(monthrange(year, month)[1], day)`);
//! * `leapdays`, applied when the resulting month is after February;
//! * the `weekday` rule (`MO(±n)`);
//! * `Add`/`Sub` with `chrono::NaiveDate`/`NaiveDateTime` (wall-clock
//!   arithmetic, like dateutil's `other.replace(**repl) + timedelta(...)`),
//!   `Neg` (relative fields negated, absolute fields kept), `Mul` by an
//!   integer (`date_range` uses `step * index`) and the addition of two
//!   deltas.
//!
//! The dateutil source is not vendored in the Odoo tree and dateutil is not
//! installed on this machine; the semantics above follow dateutil's documented
//! behaviour and the assertions in `date_utils.py`. Deviations are listed in
//! the status file.

use std::fmt;
use std::ops::{Add, Mul, Neg, Sub};

use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, NaiveDateTime, Timelike, Weekday as ChronoWeekday};

use super::DateOrDatetime;

/// One of the dateutil `weekdays` (`MO` … `SU`): a weekday plus an optional
/// occurrence number `n`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Weekday {
    /// 0 = Monday … 6 = Sunday (ISO numbering, like dateutil's MO..SU)
    pub index: u32,
    /// `None` → the next occurrence on or after the date (a matching day is
    /// kept); `n > 0` → the nth occurrence strictly after; `n < 0` → the |n|th
    /// occurrence on or before (a matching day is kept).
    pub n: Option<i64>,
}

impl Weekday {
    pub const fn new(index: u32, n: Option<i64>) -> Self {
        Weekday { index, n }
    }

    /// `MO(2)`, `SU(-1)` …: the same weekday with an occurrence number.
    pub const fn with_n(self, n: i64) -> Self {
        Weekday { index: self.index, n: Some(n) }
    }

    /// The chrono weekday of this index.
    pub fn chrono(self) -> ChronoWeekday {
        match self.index {
            0 => ChronoWeekday::Mon,
            1 => ChronoWeekday::Tue,
            2 => ChronoWeekday::Wed,
            3 => ChronoWeekday::Thu,
            4 => ChronoWeekday::Fri,
            5 => ChronoWeekday::Sat,
            _ => ChronoWeekday::Sun,
        }
    }
}

/// dateutil `MO` (Monday).
pub const MO: Weekday = Weekday::new(0, None);
/// dateutil `TU` (Tuesday).
pub const TU: Weekday = Weekday::new(1, None);
/// dateutil `WE` (Wednesday).
pub const WE: Weekday = Weekday::new(2, None);
/// dateutil `TH` (Thursday).
pub const TH: Weekday = Weekday::new(3, None);
/// dateutil `FR` (Friday).
pub const FR: Weekday = Weekday::new(4, None);
/// dateutil `SA` (Saturday).
pub const SA: Weekday = Weekday::new(5, None);
/// dateutil `SU` (Sunday).
pub const SU: Weekday = Weekday::new(6, None);

/// dateutil `weekdays`: the list of weekday instances.
pub const WEEKDAYS: [Weekday; 7] = [MO, TU, WE, TH, FR, SA, SU];

/// The port of `relativedelta`: see the module documentation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RelativeDelta {
    // relative information, the number of each component is limited to 12 for
    // months (dateutil asserts `1 <= abs(months) <= 12` when months is set)
    pub years: i64,
    pub months: i64,
    pub days: i64,
    pub leapdays: i64,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
    pub microseconds: i64,
    // absolute information
    pub year: Option<i64>,
    pub month: Option<u32>,
    pub day: Option<u32>,
    pub weekday: Option<Weekday>,
    pub hour: Option<u32>,
    pub minute: Option<u32>,
    pub second: Option<u32>,
    pub microsecond: Option<u32>,
}

impl RelativeDelta {
    /// `relativedelta(years=n)` … — one relative field, everything else zero.
    pub fn years(n: i64) -> Self {
        Self { years: n, ..Default::default() }
    }
    /// `relativedelta(months=n)`.
    pub fn months(n: i64) -> Self {
        Self { months: n, ..Default::default() }
    }
    /// `relativedelta(weeks=n)` — folded into `days` like dateutil.
    pub fn weeks(n: i64) -> Self {
        Self { days: n * 7, ..Default::default() }
    }
    /// `relativedelta(days=n)`.
    pub fn days(n: i64) -> Self {
        Self { days: n, ..Default::default() }
    }
    /// `relativedelta(hours=n)`.
    pub fn hours(n: i64) -> Self {
        Self { hours: n, ..Default::default() }
    }
    /// `relativedelta(minutes=n)`.
    pub fn minutes(n: i64) -> Self {
        Self { minutes: n, ..Default::default() }
    }
    /// `relativedelta(seconds=n)`.
    pub fn seconds(n: i64) -> Self {
        Self { seconds: n, ..Default::default() }
    }
    /// `relativedelta(microseconds=n)`.
    pub fn microseconds(n: i64) -> Self {
        Self { microseconds: n, ..Default::default() }
    }

    /// dateutil `_has_time`: whether the delta carries time information
    /// (relative or absolute). Adding such a delta to a date yields a datetime.
    pub fn has_time(&self) -> bool {
        self.hours != 0
            || self.minutes != 0
            || self.seconds != 0
            || self.microseconds != 0
            || self.hour.is_some()
            || self.minute.is_some()
            || self.second.is_some()
            || self.microsecond.is_some()
    }

    /// `calendar.monthrange(year, month)[1]` — the number of days in the month.
    pub(crate) fn days_in_month(year: i32, month: u32) -> u32 {
        match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => {
                if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                    29
                } else {
                    28
                }
            }
            _ => 0,
        }
    }

    /// dateutil `relativedelta.__add__` applied to a (naive) datetime: the
    /// absolute fields replace (with month-end clipping), the relative fields
    /// add as a duration on the wall clock, then the weekday rule applies.
    /// `None` when the resulting date is invalid (Python would raise
    /// `ValueError`/`OverflowError`).
    pub fn try_apply_to_datetime(&self, other: NaiveDateTime) -> Option<NaiveDateTime> {
        let mut year = self.year.unwrap_or(other.year() as i64) + self.years;
        let mut month = self.month.unwrap_or(other.month());
        if self.months != 0 {
            debug_assert!(
                (1..=12).contains(&self.months.abs()),
                "relativedelta: 1 <= abs(months) <= 12 (dateutil assertion)"
            );
            let total = month as i64 + self.months;
            if total > 12 {
                year += 1;
                month = (total - 12) as u32;
            } else if total < 1 {
                year -= 1;
                month = (total + 12) as u32;
            } else {
                month = total as u32;
            }
        }
        let day = Self::days_in_month(year as i32, month).min(self.day.unwrap_or(other.day()));

        // absolute fields replace on the wall clock, like `other.replace(**repl)`
        let replaced = NaiveDate::from_ymd_opt(year as i32, month, day)?
            .and_hms_micro_opt(
                self.hour.unwrap_or(other.hour()),
                self.minute.unwrap_or(other.minute()),
                self.second.unwrap_or(other.second()),
                self.microsecond.unwrap_or(other.nanosecond() / 1_000),
            )?;

        // relative fields add as a duration
        let mut days = self.days;
        if self.leapdays != 0 && month > 2 {
            days += self.leapdays;
        }
        let duration = ChronoDuration::days(days)
            .checked_add(&ChronoDuration::hours(self.hours))?
            .checked_add(&ChronoDuration::minutes(self.minutes))?
            .checked_add(&ChronoDuration::seconds(self.seconds))?
            .checked_add(&ChronoDuration::microseconds(self.microseconds))?;
        let mut ret = replaced.checked_add_signed(duration)?;

        if let Some(weekday) = &self.weekday {
            let jump = weekday_jump(ret.weekday().num_days_from_monday() as i64, weekday.index as i64, weekday.n);
            ret = ret.checked_add_signed(ChronoDuration::days(jump))?;
        }
        Some(ret)
    }

    /// dateutil `relativedelta.__add__` applied to a date: a delta with time
    /// components combines the date with `time.min` and yields a datetime;
    /// a date-only delta yields a date.
    pub fn apply_to_date(&self, other: NaiveDate) -> DateOrDatetime {
        if self.has_time() {
            let midnight = other
                .and_hms_opt(0, 0, 0)
                .unwrap_or_else(|| panic!("relativedelta: invalid date {other}"));
            DateOrDatetime::Datetime(self.apply_or_panic(midnight))
        } else {
            let midnight = other
                .and_hms_opt(0, 0, 0)
                .unwrap_or_else(|| panic!("relativedelta: invalid date {other}"));
            let applied = self.apply_or_panic(midnight);
            DateOrDatetime::Date(applied.date())
        }
    }

    /// [`RelativeDelta::try_apply_to_datetime`] with a panic where Python would
    /// raise (`ValueError`/`OverflowError`), for the `Add` implementations.
    fn apply_or_panic(&self, other: NaiveDateTime) -> NaiveDateTime {
        self.try_apply_to_datetime(other)
            .unwrap_or_else(|| panic!("relativedelta: date out of range (Python would raise)"))
    }
}

/// The weekday rule of dateutil's `relativedelta.__add__` (see [`Weekday`]).
fn weekday_jump(current: i64, target: i64, n: Option<i64>) -> i64 {
    let base = (target - current).rem_euclid(7);
    match n {
        // the next occurrence on or after, staying on a matching day
        None => base,
        Some(k) if k > 0 => {
            let base = if base == 0 { 7 } else { base };
            base + (k - 1) * 7
        }
        // the nth occurrence on or before, staying on a matching day
        Some(k) => {
            let base = if base == 0 { 0 } else { base - 7 };
            base + (k + 1) * 7
        }
    }
}

impl Add<RelativeDelta> for NaiveDateTime {
    type Output = NaiveDateTime;
    fn add(self, rhs: RelativeDelta) -> NaiveDateTime {
        rhs.apply_or_panic(self)
    }
}

impl Add<&RelativeDelta> for NaiveDateTime {
    type Output = NaiveDateTime;
    fn add(self, rhs: &RelativeDelta) -> NaiveDateTime {
        rhs.apply_or_panic(self)
    }
}

impl Add<RelativeDelta> for NaiveDate {
    type Output = DateOrDatetime;
    fn add(self, rhs: RelativeDelta) -> DateOrDatetime {
        rhs.apply_to_date(self)
    }
}

impl Add<&RelativeDelta> for NaiveDate {
    type Output = DateOrDatetime;
    fn add(self, rhs: &RelativeDelta) -> DateOrDatetime {
        rhs.apply_to_date(self)
    }
}

/// dateutil `__neg__`: relative fields are negated, absolute fields (and the
/// weekday) are kept.
impl Neg for RelativeDelta {
    type Output = RelativeDelta;
    fn neg(self) -> RelativeDelta {
        RelativeDelta {
            years: -self.years,
            months: -self.months,
            days: -self.days,
            leapdays: -self.leapdays,
            hours: -self.hours,
            minutes: -self.minutes,
            seconds: -self.seconds,
            microseconds: -self.microseconds,
            year: self.year,
            month: self.month,
            day: self.day,
            weekday: self.weekday,
            hour: self.hour,
            minute: self.minute,
            second: self.second,
            microsecond: self.microsecond,
        }
    }
}

impl Neg for &RelativeDelta {
    type Output = RelativeDelta;
    fn neg(self) -> RelativeDelta {
        Neg::neg(self.clone())
    }
}

/// dateutil `__rsub__`: `date - relativedelta` is `date + (-relativedelta)`.
impl Sub<RelativeDelta> for NaiveDateTime {
    type Output = NaiveDateTime;
    fn sub(self, rhs: RelativeDelta) -> NaiveDateTime {
        (-rhs).apply_or_panic(self)
    }
}

impl Sub<&RelativeDelta> for NaiveDateTime {
    type Output = NaiveDateTime;
    fn sub(self, rhs: &RelativeDelta) -> NaiveDateTime {
        (-rhs).apply_or_panic(self)
    }
}

impl Sub<RelativeDelta> for NaiveDate {
    type Output = DateOrDatetime;
    fn sub(self, rhs: RelativeDelta) -> DateOrDatetime {
        (-rhs).apply_to_date(self)
    }
}

impl Sub<&RelativeDelta> for NaiveDate {
    type Output = DateOrDatetime;
    fn sub(self, rhs: &RelativeDelta) -> DateOrDatetime {
        (-rhs).apply_to_date(self)
    }
}

/// dateutil `__mul__`: relative fields are multiplied, absolute fields (and
/// the weekday) are kept.
impl Mul<i64> for RelativeDelta {
    type Output = RelativeDelta;
    fn mul(self, rhs: i64) -> RelativeDelta {
        RelativeDelta {
            years: self.years * rhs,
            months: self.months * rhs,
            days: self.days * rhs,
            leapdays: self.leapdays * rhs,
            hours: self.hours * rhs,
            minutes: self.minutes * rhs,
            seconds: self.seconds * rhs,
            microseconds: self.microseconds * rhs,
            year: self.year,
            month: self.month,
            day: self.day,
            weekday: self.weekday,
            hour: self.hour,
            minute: self.minute,
            second: self.second,
            microsecond: self.microsecond,
        }
    }
}

/// dateutil `__add__` between two relativedeltas: relative fields are summed,
/// the first defined absolute field wins and a set weekday wins.
impl Add for RelativeDelta {
    type Output = RelativeDelta;
    fn add(self, rhs: RelativeDelta) -> RelativeDelta {
        RelativeDelta {
            years: self.years + rhs.years,
            months: self.months + rhs.months,
            days: self.days + rhs.days,
            leapdays: self.leapdays + rhs.leapdays,
            hours: self.hours + rhs.hours,
            minutes: self.minutes + rhs.minutes,
            seconds: self.seconds + rhs.seconds,
            microseconds: self.microseconds + rhs.microseconds,
            year: self.year.or(rhs.year),
            month: self.month.or(rhs.month),
            day: self.day.or(rhs.day),
            weekday: self.weekday.or(rhs.weekday),
            hour: self.hour.or(rhs.hour),
            minute: self.minute.or(rhs.minute),
            second: self.second.or(rhs.second),
            microsecond: self.microsecond.or(rhs.microsecond),
        }
    }
}

impl fmt::Display for RelativeDelta {
    /// Python's repr: `relativedelta(days=+1, hours=+2)` — relative fields
    /// carry an explicit sign, absolute fields are plain values, the weekday
    /// is rendered as `MO(+1)` etc.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<String> = Vec::new();
        let relative = [
            ("years", self.years),
            ("months", self.months),
            ("days", self.days),
            ("leapdays", self.leapdays),
            ("hours", self.hours),
            ("minutes", self.minutes),
            ("seconds", self.seconds),
            ("microseconds", self.microseconds),
        ];
        for (name, value) in relative {
            if value != 0 {
                parts.push(format!("{name}={value:+}"));
            }
        }
        let absolute = [
            ("year", self.year),
            ("month", self.month.map(i64::from)),
            ("day", self.day.map(i64::from)),
            ("hour", self.hour.map(i64::from)),
            ("minute", self.minute.map(i64::from)),
            ("second", self.second.map(i64::from)),
            ("microsecond", self.microsecond.map(i64::from)),
        ];
        for (name, value) in absolute {
            if let Some(value) = value {
                parts.push(format!("{name}={value}"));
            }
        }
        if let Some(weekday) = &self.weekday {
            let name = match weekday.index {
                0 => "MO",
                1 => "TU",
                2 => "WE",
                3 => "TH",
                4 => "FR",
                5 => "SA",
                _ => "SU",
            };
            match weekday.n {
                None => parts.push(format!("weekday={name}")),
                Some(n) => parts.push(format!("weekday={name}({n:+})")),
            }
        }
        write!(f, "relativedelta({})", parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn dt(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, mi, s).unwrap()
    }

    #[test]
    fn month_end_clipping() {
        // dateutil docstring: datetime(2003, 3, 31)+relativedelta(months=+1) -> 2003-04-30
        assert_eq!(dt(2003, 3, 31, 0, 0, 0) + RelativeDelta::months(1), dt(2003, 4, 30, 0, 0, 0));
        // months=+6 over a month-end
        assert_eq!(date(2026, 1, 31) + RelativeDelta::months(1), DateOrDatetime::Date(date(2026, 2, 28)));
        // absolute day replaces, months carry over the year
        assert_eq!(date(2026, 11, 15) + RelativeDelta { months: 1, day: Some(1), ..Default::default() },
            DateOrDatetime::Date(date(2026, 12, 1)));
        assert_eq!(date(2026, 12, 15) + RelativeDelta { months: 1, day: Some(1), ..Default::default() },
            DateOrDatetime::Date(date(2027, 1, 1)));
        // years add onto the absolute year
        assert_eq!(date(2026, 5, 10) - RelativeDelta::years(1), DateOrDatetime::Date(date(2025, 5, 10)));
    }

    #[test]
    fn relative_durations() {
        assert_eq!(dt(2003, 1, 28, 0, 0, 0) + RelativeDelta::days(40), dt(2003, 3, 9, 0, 0, 0));
        assert_eq!(dt(2026, 1, 1, 12, 0, 0) + RelativeDelta::hours(25), dt(2026, 1, 2, 13, 0, 0));
        assert_eq!(dt(2026, 1, 1, 12, 0, 0) + RelativeDelta::weeks(1), dt(2026, 1, 8, 12, 0, 0));
        assert_eq!(dt(2026, 1, 1, 0, 0, 0) - RelativeDelta::hours(1), dt(2025, 12, 31, 23, 0, 0));
    }

    #[test]
    fn absolute_replacement() {
        // TRUNCATE_TODAY-like: absolute zeros truncate the wall clock
        let truncate = RelativeDelta { hour: Some(0), minute: Some(0), second: Some(0), microsecond: Some(0), ..Default::default() };
        assert_eq!(dt(2026, 12, 21, 13, 45, 59) + truncate, dt(2026, 12, 21, 0, 0, 0));
        // absolute hour=0 replaces (None falls back to the original value)
        let set_hour = RelativeDelta { hour: Some(3), ..Default::default() };
        assert_eq!(dt(2026, 12, 21, 13, 45, 0) + set_hour, dt(2026, 12, 21, 3, 45, 0));
    }

    #[test]
    fn weekday_rules() {
        // 2026-12-21 is a Monday
        let monday = date(2026, 12, 21);
        assert_eq!(monday + RelativeDelta { weekday: Some(MO), ..Default::default() }, DateOrDatetime::Date(monday));
        assert_eq!(monday + RelativeDelta { weekday: Some(MO.with_n(1)), ..Default::default() }, DateOrDatetime::Date(date(2026, 12, 28)));
        assert_eq!(monday + RelativeDelta { weekday: Some(MO.with_n(2)), ..Default::default() }, DateOrDatetime::Date(date(2027, 1, 4)));
        // n = -1 keeps a matching day (Odoo's weekstart: "if day is already that
        // weekday, it is returned unchanged")
        assert_eq!(monday + RelativeDelta { weekday: Some(MO.with_n(-1)), ..Default::default() }, DateOrDatetime::Date(monday));
        assert_eq!(monday + RelativeDelta { weekday: Some(SU.with_n(-1)), ..Default::default() }, DateOrDatetime::Date(date(2026, 12, 20)));
        // dateutil docstring: Thu 2003-09-25 + MO -> 2003-09-29; + MO(+2) -> 2003-10-06
        let thursday = date(2003, 9, 25);
        assert_eq!(thursday + RelativeDelta { weekday: Some(MO), ..Default::default() }, DateOrDatetime::Date(date(2003, 9, 29)));
        assert_eq!(thursday + RelativeDelta { weekday: Some(MO.with_n(2)), ..Default::default() }, DateOrDatetime::Date(date(2003, 10, 6)));
        // datetime + weekday keeps the time
        let got = dt(2026, 12, 21, 10, 30, 0) + RelativeDelta { weekday: Some(FR), ..Default::default() };
        assert_eq!(got, dt(2026, 12, 25, 10, 30, 0));
    }

    #[test]
    fn leapdays_applied_after_february() {
        // like l10n_uk_reports: today + relativedelta(months=6, leapdays=-1)
        let delta = RelativeDelta { months: 6, leapdays: -1, ..Default::default() };
        assert_eq!(date(2026, 6, 15) + delta, DateOrDatetime::Date(date(2026, 12, 14)));
        // month <= 2: no leapday adjustment
        let delta = RelativeDelta { months: 1, leapdays: -1, ..Default::default() };
        assert_eq!(date(2026, 1, 15) + delta, DateOrDatetime::Date(date(2026, 2, 15)));
    }

    #[test]
    fn date_with_time_parts_yields_datetime() {
        // date + relativedelta(hours=1) is a datetime in Python (combined with
        // time.min first)
        let got = date(2026, 12, 21) + RelativeDelta::hours(25);
        assert_eq!(got, DateOrDatetime::Datetime(dt(2026, 12, 22, 1, 0, 0)));
        let got = date(2026, 12, 21) - RelativeDelta::hours(1);
        assert_eq!(got, DateOrDatetime::Datetime(dt(2026, 12, 20, 23, 0, 0)));
    }

    #[test]
    fn combining_and_scaling() {
        // relativedelta + relativedelta
        let combined = RelativeDelta::months(1) + RelativeDelta::days(3);
        // Jan 28 + 1 month = Feb 28 (clipped), + 3 days = Mar 3
        assert_eq!(date(2026, 1, 28) + combined, DateOrDatetime::Date(date(2026, 3, 3)));
        // step * index (date_range)
        let step = RelativeDelta::months(1);
        assert_eq!(date(2026, 1, 31) + step * 2, DateOrDatetime::Date(date(2026, 3, 31)));
        // Neg keeps absolute fields
        let neg = -RelativeDelta { months: 2, day: Some(1), ..Default::default() };
        assert_eq!(neg.months, -2);
        assert_eq!(neg.day, Some(1));
    }

    #[test]
    fn has_time() {
        assert!(!RelativeDelta::months(1).has_time());
        assert!(!RelativeDelta::days(3).has_time());
        assert!(RelativeDelta::hours(1).has_time());
        assert!(RelativeDelta { hour: Some(0), ..Default::default() }.has_time());
        assert!(!RelativeDelta { weekday: Some(MO), ..Default::default() }.has_time());
    }

    #[test]
    fn invalid_dates_return_none() {
        // day=45 is clipped to the month length like Python's min(monthrange[1], day)
        let delta = RelativeDelta { day: Some(45), ..Default::default() };
        assert_eq!(delta.try_apply_to_datetime(dt(2026, 1, 10, 0, 0, 0)), Some(dt(2026, 1, 31, 0, 0, 0)));
        // year out of chrono's range (Python's datetime is limited to 9999;
        // chrono goes further, so only beyond ~262143 it is really unrepresentable)
        let delta = RelativeDelta { years: 260_000, ..Default::default() };
        assert_eq!(delta.try_apply_to_datetime(dt(5000, 1, 10, 0, 0, 0)), None);
    }

    #[test]
    fn display_like_python_repr() {
        assert_eq!(RelativeDelta::days(1).to_string(), "relativedelta(days=+1)");
        assert_eq!(RelativeDelta::months(-2).to_string(), "relativedelta(months=-2)");
        assert_eq!(
            RelativeDelta { months: 1, days: 3, hour: Some(0), ..Default::default() }.to_string(),
            "relativedelta(months=+1, days=+3, hour=0)"
        );
        assert_eq!(
            RelativeDelta { weekday: Some(SU.with_n(-1)), ..Default::default() }.to_string(),
            "relativedelta(weekday=SU(-1))"
        );
        assert_eq!(RelativeDelta::default().to_string(), "relativedelta()");
    }

    #[test]
    fn days_in_month_matches_calendar() {
        assert_eq!(RelativeDelta::days_in_month(2026, 1), 31);
        assert_eq!(RelativeDelta::days_in_month(2026, 2), 28);
        assert_eq!(RelativeDelta::days_in_month(2024, 2), 29);
        assert_eq!(RelativeDelta::days_in_month(2000, 2), 29);
        assert_eq!(RelativeDelta::days_in_month(1900, 2), 28);
        assert_eq!(RelativeDelta::days_in_month(2026, 4), 30);
        assert_eq!(RelativeDelta::days_in_month(2026, 12), 31);
    }
}
