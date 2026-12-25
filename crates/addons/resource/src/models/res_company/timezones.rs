//! Port of the module-level timezone helpers `res_company.py` uses (unit
//! resource-mdl-res_company): the `_tz_get` selection list (imported from
//! `odoo/addons/base/models/res_partner.py`), the `country_timezones()` mapping
//! of `odoo/modules/db.py` and the IANA-name resolution the calendar
//! computations of this unit need.
//!
//! The aware datetimes of the computation API are represented as
//! `DateTime<FixedOffset>` — the wall clock with the offset the timezone
//! resolves to at that wall time, i.e. exactly what Python's aware datetimes
//! carry (their tzinfo is the resolved offset). The timezone *rules* are only
//! needed to resolve a wall time or an instant: the resolution goes through
//! `Environment::tz` (which parses the IANA name from a context) inside the
//! synchronous helpers of this module — the `chrono-tz` timezone is never held
//! across an `.await` point (see the status file).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use chrono::{DateTime, Duration as ChronoDuration, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, Offset as _, TimeZone};
use odoo::prelude::*;

use odoo_orm::environments::Environment;

use odoo_tools::date_utils::all_timezones;

/// The timezones of `fields.Selection(_tz_get, ...)` on `res.company`
/// (res_company.py:15, the callable being res_partner.py:138 over `_tzs`,
/// res_partner.py:137): every timezone of `odoo.tools.date_utils.all_timezones`,
/// sorted, with the POSIX `Etc/*` entries moved at the end (see bug 1086728).
///
/// A local copy of the `base` port's `_TZS` — this unit crate does not depend
/// on `odoo_addon_base` (see the status file; the integrator points the field
/// at `odoo_addon_base::models::res_partner::_TZS` after the merge).
pub static _TZS: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    let mut tzs: Vec<String> = all_timezones().to_vec();
    tzs.sort_by_key(|tz| {
        // Python: `tz if not tz.startswith('Etc/') else '_'`
        if tz.starts_with("Etc/") {
            "_".to_string()
        } else {
            tz.clone()
        }
    });
    tzs.into_iter().map(|tz| (tz.clone(), tz)).collect()
});

/// `_tz_get(self)` (res_partner.py:138): the selection list of `_tzs`. The
/// Python function is a module-level helper imported by `res_company.py`.
pub fn _tz_get() -> Vec<(String, String)> {
    _TZS.clone()
}

/// `country_timezones()` (odoo/modules/db.py:279, imported as
/// `_country_timezones` by res_company.py:5): the mapping country code → list
/// of timezones, read from the `zone.tab` file of the timezone database.
/// Cached like the Python `@functools.cache`.
///
/// The Python looks for the file in the `tzdata` package first, then in the
/// paths of `zoneinfo.TZPATH`; the port has no `tzdata` package, so only the
/// filesystem paths are searched. When none of them has `zone.tab` the result
/// is an empty mapping — which is also what Python returns then.
pub fn country_timezones() -> &'static BTreeMap<String, Vec<String>> {
    static MAP: LazyLock<BTreeMap<String, Vec<String>>> = LazyLock::new(|| {
        let mut zonemap: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for path in tzpaths() {
            let Ok(content) = std::fs::read_to_string(path.join("zone.tab")) else {
                // Python: `except FileNotFoundError: continue`
                continue;
            };
            for line in content.lines() {
                if line.starts_with('#') {
                    continue;
                }
                // Python: `code, _coordinates, zone = line.split(None, 4)[:3]`
                let mut parts = line.split_whitespace();
                let (Some(code), Some(_coordinates), Some(zone)) = (parts.next(), parts.next(), parts.next())
                else {
                    continue;
                };
                // Python: `if zone not in all_timezones: continue`
                if !all_timezones().iter().any(|tz| tz == zone) {
                    continue;
                }
                zonemap.entry(code.to_string()).or_default().push(zone.to_string());
            }
            break;
        }
        zonemap
    });
    &MAP
}

/// `TZPATH` (`zoneinfo.TZPATH`): `PYTHONTZPATH` when set, else the POSIX
/// defaults of the `zoneinfo` module.
fn tzpaths() -> Vec<PathBuf> {
    if let Ok(value) = std::env::var("PYTHONTZPATH") {
        return value.split(':').map(PathBuf::from).collect();
    }
    ["/usr/share/zoneinfo", "/usr/lib/zoneinfo", "/usr/share/lib/zoneinfo", "/usr/etc/zoneinfo", "/etc/zoneinfo"]
        .iter()
        .map(PathBuf::from)
        .collect()
}

/// The chrono-tz timezone of an IANA name: `Environment::tz` parses the name
/// from a derived environment carrying only the name (cached by the
/// transaction like any environment). An invalid name falls back on UTC, as
/// `Environment::tz` does — Python's `ZoneInfo(name)` would raise `ValueError`
/// instead. The resolved timezone is only used within the synchronous helpers
/// below, never held across an `.await` point.
fn resolve_tz(env: &Environment, name: &str) -> impl TimeZone + Clone {
    let derived = env
        .derived(None, Some(vals! {"tz": name}), None)
        .expect("derived environment for the timezone resolution");
    derived.tz()
}

/// Python `datetime.combine(day, time, tzinfo=tz)` with `fold=0` semantics:
/// ambiguous local times take the earlier offset, non-existent ones (DST gaps)
/// the offset in effect just before the transition — exactly what a `ZoneInfo`
/// aware datetime with `fold=0` resolves to.
pub fn localize_wall(env: &Environment, tz_name: &str, naive: NaiveDateTime) -> DateTime<FixedOffset> {
    let tz = resolve_tz(env, tz_name);
    let resolved_offset = match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => dt.offset().fix(),
        LocalResult::Ambiguous(earliest, _latest) => earliest.offset().fix(),
        LocalResult::None => {
            // a gap: use the offset in effect one day before the wall time
            let probe = naive - ChronoDuration::days(1);
            tz.offset_from_utc_datetime(&probe).fix()
        }
    };
    // a fixed offset resolves every wall time
    resolved_offset
        .fix()
        .from_local_datetime(&naive)
        .single()
        .expect("a fixed offset resolves every wall time")
}

/// Python `datetime.combine(day, time, tzinfo=tz)`.
pub fn combine(env: &Environment, tz_name: &str, day: NaiveDate, time: NaiveTime) -> DateTime<FixedOffset> {
    localize_wall(env, tz_name, NaiveDateTime::new(day, time))
}

/// Python `dt.astimezone(ZoneInfo(name))` on a naive-UTC datetime (the port's
/// value model): the instant re-expressed in the timezone's local wall clock
/// and offset.
pub fn astimezone(env: &Environment, tz_name: &str, naive_utc: NaiveDateTime) -> DateTime<FixedOffset> {
    let tz = resolve_tz(env, tz_name);
    let resolved = tz.from_utc_datetime(&naive_utc);
    let offset = resolved.offset().fix();
    offset.from_utc_datetime(&naive_utc)
}

/// Python `dt + timedelta(seconds=...)` on an aware datetime: wall-clock
/// arithmetic, the offset being re-derived from the new wall time (`fold=0`).
pub fn add_seconds(env: &Environment, tz_name: &str, dt: &DateTime<FixedOffset>, seconds: f64) -> DateTime<FixedOffset> {
    let delta = ChronoDuration::microseconds((seconds * 1_000_000.0).round() as i64);
    localize_wall(env, tz_name, dt.naive_local() + delta)
}

/// Python `dt + timedelta(days=...)` on an aware datetime.
pub fn add_days(env: &Environment, tz_name: &str, dt: &DateTime<FixedOffset>, days: i64) -> DateTime<FixedOffset> {
    localize_wall(env, tz_name, dt.naive_local() + ChronoDuration::days(days))
}
