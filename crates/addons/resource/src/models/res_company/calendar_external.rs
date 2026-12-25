//! Port of `odoo/addons/resource/models/resource_calendar.py` (unit
//! resource-mdl-res_company), external API part: `get_work_hours_count`
//! (resource_calendar.py:897), `get_work_duration_data` (:944), `plan_hours`
//! (:973) and `plan_days` (:1028).
//!
//! The window loops of ``plan_hours`` / ``plan_days`` walk the calendar by
//! windows of 14 days through the shared `window_intervals` fetch below; the
//! result crosses back as the timezone of ``day_dt`` (Python: `revert =
//! to_timezone(day_dt.tzinfo)`), or ``False`` when the search range ran out.

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use odoo_tools::date_utils::time_max;

use odoo_orm::identifiers::Id;
use super::calendar::{id_of, ret_value};

use super::intervals::{add_seconds as iv_add_seconds, 
    aware_to_value, hours_between, intervals_map_get, resource_key, split_aware_value,
    utc_instant, CalIntervals, TIME_MIN,
};
use super::timezones::{add_days, astimezone, combine};

// ---------------------------------------------------------------------------
// get_work_hours_count (resource_calendar.py:897-942).
// ---------------------------------------------------------------------------

method! {
    /// `get_work_hours_count(self, start_dt, end_dt, compute_leaves=True, domain=None)`
    /// (resource_calendar.py:897): the number of calendar-level work hours
    /// between two dates or datetimes (no resource: only global leaves are
    /// deducted).
    pub async fn get_work_hours_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let start_value: Value = p.get("start_dt", Value::Null)?;
        let end_value: Value = p.get("end_dt", Value::Null)?;
        let compute_leaves: bool = p.get("compute_leaves", true)?;
        let domain_value: Option<Value> = p.opt("domain")?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `tz = ZoneInfo(self.env.company.tz)`
        let company_tz_name = recs
            .env()
            .company()
            .await?
            .get("tz")
            .await?
            .as_str()
            .unwrap_or("UTC")
            .to_string();
        // Python: `if not isinstance(start_dt, datetime): start_dt = datetime.combine(start_dt, time.min, tz)`
        // — a naive datetime means UTC and keeps its instant (``astimezone``)
        let start = match start_value.as_datetime() {
            Some(instant) => utc_instant(instant),
            None => {
                let Some(date) = start_value.as_date() else {
                    return Err(OdooError::internal("start_dt is not a date or datetime"));
                };
                combine(recs.env(), &company_tz_name, date, TIME_MIN)
            }
        };
        let end = match end_value.as_datetime() {
            Some(instant) => utc_instant(instant),
            None => {
                let Some(date) = end_value.as_date() else {
                    return Err(OdooError::internal("end_dt is not a date or datetime"));
                };
                combine(recs.env(), &company_tz_name, date, time_max())
            }
        };
        // Python: `if compute_leaves: intervals = self._work_intervals_batch(start_dt, end_dt, domain=domain)[False]`
        // `else: intervals = self._attendance_intervals_batch(start_dt, end_dt)[False]`
        let intervals_value = if compute_leaves {
            let mut kwargs2 = Object::new();
            if let Some(domain) = domain_value {
                kwargs2.insert("domain".to_string(), domain);
            }
            ret_value(
                recs.call(
                    "_work_intervals_batch",
                    &[aware_to_value(&start, &company_tz_name), aware_to_value(&end, &company_tz_name)],
                    &kwargs2,
                )
                .await?,
                "_work_intervals_batch",
            )?
        } else {
            ret_value(
                recs.call(
                    "_attendance_intervals_batch",
                    &[aware_to_value(&start, &company_tz_name), aware_to_value(&end, &company_tz_name)],
                    &Object::new(),
                )
                .await?,
                "_attendance_intervals_batch",
            )?
        };
        // the calendar-level entry of the default group (the timezone of
        // ``start_dt``, i.e. the company timezone)
        let intervals = intervals_map_get(&intervals_value, "False")?;
        // Python: `sum((stop - start).total_seconds() / 3600 for start, stop, meta in intervals)`
        let hours: f64 = intervals.iter().map(|(start, stop, _meta)| hours_between(start, stop)).sum();
        Ok(Ret::Value(Value::from(hours)))
    }
}

// ---------------------------------------------------------------------------
// get_work_duration_data (resource_calendar.py:944-971).
// ---------------------------------------------------------------------------

method! {
    /// `get_work_duration_data(self, from_datetime, to_datetime, compute_leaves=True, domain=None)`
    /// (resource_calendar.py:944): the calendar-level working duration of a
    /// period, in days and hours, only based on this calendar (no resource:
    /// only global leaves are deducted).
    pub async fn get_work_duration_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let from_value: Value = p.get("from_datetime", Value::Null)?;
        let to_value: Value = p.get("to_datetime", Value::Null)?;
        let compute_leaves: bool = p.get("compute_leaves", true)?;
        let domain_value: Option<Value> = p.opt("domain")?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `from_datetime = localized(from_datetime)` — in the port a
        // naive datetime means UTC (the aware convention keeps a timezone name)
        let (from_instant, from_tz_name) = split_aware_value(&from_value)?;
        let (to_instant, _to_tz_name) = split_aware_value(&to_value)?;
        let from_datetime = utc_instant(from_instant);
        let to_datetime = utc_instant(to_instant);
        // Python: `if compute_leaves: intervals = self._work_intervals_batch(from, to, domain=domain)[False]`
        // `else: intervals = self._attendance_intervals_batch(from, to, domain=domain)[False]`
        let mut kwargs2 = Object::new();
        if let Some(domain) = domain_value {
            kwargs2.insert("domain".to_string(), domain);
        }
        let intervals_value = if compute_leaves {
            ret_value(
                recs.call(
                    "_work_intervals_batch",
                    &[aware_to_value(&from_datetime, &from_tz_name), aware_to_value(&to_datetime, &from_tz_name)],
                    &kwargs2,
                )
                .await?,
                "_work_intervals_batch",
            )?
        } else {
            ret_value(
                recs.call(
                    "_attendance_intervals_batch",
                    &[aware_to_value(&from_datetime, &from_tz_name), aware_to_value(&to_datetime, &from_tz_name)],
                    &kwargs2,
                )
                .await?,
                "_attendance_intervals_batch",
            )?
        };
        let intervals = intervals_map_get(&intervals_value, "False")?;
        // Python: `return self._get_attendance_intervals_days_data(intervals)` —
        // the intervals cross as aware triples (Python: their tzinfo)
        let triples_value = Value::from_vec(
            intervals
                .iter()
                .map(|(start, stop, meta)| {
                    v!([
                        aware_to_value(start, &from_tz_name),
                        aware_to_value(stop, &from_tz_name),
                        super::intervals::meta_to_value(meta),
                    ])
                })
                .collect::<Vec<_>>(),
        );
        recs.call("_get_attendance_intervals_days_data", &[triples_value], &Object::new()).await
    }
}

// ---------------------------------------------------------------------------
// The window-interval fetch of plan_hours / plan_days.
// ---------------------------------------------------------------------------

/// `get_intervals(dt, dt + delta)[resource_id]` of the Python source: the
/// calendar-level (``resource_id = None`` / Python ``False``) or per-resource
/// work / attendance intervals of one 14-day window.
///
/// The intervals are fetched with the timezone ``tz_name`` and re-expressed as
/// instants in ``tz`` (both name the same timezone: the conversion keeps the
/// instants, only the wall clock changes).
pub async fn window_intervals(
    recs: &Records,
    compute_leaves: bool,
    start: &DateTime<FixedOffset>,
    end: &DateTime<FixedOffset>,
    tz_name: &str,
    domain: Option<Value>,
    resources_per_tz: Option<Value>,
    resource_id: Option<i64>,
) -> OdooResult<CalIntervals> {
    let mut kwargs = Object::new();
    if let Some(domain) = domain {
        kwargs.insert("domain".to_string(), domain);
    }
    let result = if compute_leaves {
        // Python: `get_intervals = partial(self._work_intervals_batch, domain=domain, resources_per_tz=resources_per_tz)`
        if let Some(resources_per_tz) = resources_per_tz {
            kwargs.insert("resources_per_tz".to_string(), resources_per_tz);
        }
        ret_value(
            recs.call("_work_intervals_batch", &[aware_to_value(start, tz_name), aware_to_value(end, tz_name)], &kwargs).await?,
            "_work_intervals_batch",
        )?
    } else {
        // Python: `get_intervals = self._attendance_intervals_batch`
        ret_value(
            recs.call(
                "_attendance_intervals_batch",
                &[aware_to_value(start, tz_name), aware_to_value(end, tz_name)],
                &kwargs,
            )
            .await?,
            "_attendance_intervals_batch",
        )?
    };
    // Python: `get_intervals(dt, dt + delta)[resource_id]` — the bounds
    // cross as naive UTC and come back as aware UTC instants
    intervals_map_get(&result, &resource_key(resource_id))
}

// ---------------------------------------------------------------------------
// plan_hours (resource_calendar.py:973-1026).
// ---------------------------------------------------------------------------

method! {
    /// `plan_hours(self, hours, day_dt, compute_leaves=False, domain=None, resource=None)`
    /// (resource_calendar.py:973): the datetime reached after working
    /// ``hours`` hours from ``day_dt`` according to this calendar (going
    /// backwards if ``hours`` is negative). With ``hours=0``, return
    /// ``day_dt`` if it is within work time, else the start of the next work
    /// interval.
    ///
    /// The result is expressed in the timezone of ``day_dt`` (Python:
    /// ``revert = to_timezone(day_dt.tzinfo)``), or ``False`` when not found
    /// within the search range (100 windows of 14 days).
    pub async fn plan_hours(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut hours: f64 = p.get("hours", 0.0)?;
        let day_dt_value: Value = p.get("day_dt", Value::Null)?;
        let compute_leaves: bool = p.get("compute_leaves", false)?;
        let domain_value: Option<Value> = p.opt("domain")?;
        let resource_value: Option<Value> = p.opt("resource")?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `revert = to_timezone(day_dt.tzinfo)` — kept as the timezone
        // name the result is expressed in
        let (day_dt_instant, day_dt_tz_name) = split_aware_value(&day_dt_value)?;
        // Python: `day_dt = day_dt.astimezone(ZoneInfo(resource.tz if resource else self.env.company.tz))`
        let resource = match resource_value.filter(|value| value.is_truthy()) {
            Some(value) => recs.model("resource.resource").browse(vec![Id::from_value(&value)?]),
            None => recs.model("resource.resource"),
        };
        let tz_name = if !resource.is_empty() {
            resource.get("tz").await?.as_str().unwrap_or("UTC").to_string()
        } else {
            recs.env().company().await?.get("tz").await?.as_str().unwrap_or("UTC").to_string()
        };
        let day_dt = astimezone(recs.env(), &tz_name, day_dt_instant);

        // Python: `if compute_leaves: resources_per_tz = resource._get_resources_per_tz(); resource_id = resource.id`
        // `else: resource_id = False` — the port fetches the groups lazily in
        // every window through `window_intervals`
        let (compute_leaves, resources_per_tz, resource_id) = if compute_leaves {
            let resources_per_tz = ret_value(
                resource.call("_get_resources_per_tz", &[], &Object::new()).await?,
                "_get_resources_per_tz",
            )?;
            (true, Some(resources_per_tz), id_of(&resource)?)
        } else {
            (false, None, None)
        };

        // Python: `if hours >= 0:` — forwards
        if hours >= 0.0 {
            for n in 0..100i64 {
                // Python: `dt = day_dt + delta * n`
                let dt = add_days(recs.env(), &tz_name, &day_dt, 14 * n);
                let window_end = add_days(recs.env(), &tz_name, &day_dt, 14 * (n + 1));
                let intervals = window_intervals(
                    recs,
                    compute_leaves,
                    &dt,
                    &window_end,
                    &tz_name,
                    domain_value.clone(),
                    resources_per_tz.clone(),
                    resource_id,
                )
                .await?;
                for (start, stop, _meta) in intervals.iter() {
                    let interval_hours = hours_between(start, stop);
                    if hours <= interval_hours {
                        // Python: `return revert(start + timedelta(hours=hours))`
                        let result = iv_add_seconds(start, hours);
                        return Ok(Ret::Value(aware_to_value(&result, &day_dt_tz_name)));
                    }
                    hours -= interval_hours;
                }
            }
            return Ok(Ret::Value(v!(false)));
        }
        hours = -hours;
        for n in 0..100i64 {
            // Python: `dt = day_dt - delta * n`
            let dt = add_days(recs.env(), &tz_name, &day_dt, -14 * n);
            let window_start = add_days(recs.env(), &tz_name, &day_dt, -14 * (n + 1));
            let intervals = window_intervals(
                recs,
                compute_leaves,
                &window_start,
                &dt,
                &tz_name,
                domain_value.clone(),
                resources_per_tz.clone(),
                resource_id,
            )
            .await?;
            // Python: `for start, stop, _meta in reversed(...)`
            for (start, stop, _meta) in intervals.iter_rev() {
                let interval_hours = hours_between(start, stop);
                if hours <= interval_hours {
                    // Python: `return revert(stop - timedelta(hours=hours))`
                    let result = iv_add_seconds(stop, -hours);
                    return Ok(Ret::Value(aware_to_value(&result, &day_dt_tz_name)));
                }
                hours -= interval_hours;
            }
        }
        Ok(Ret::Value(v!(false)))
    }
}

// ---------------------------------------------------------------------------
// plan_days (resource_calendar.py:1028-1080).
// ---------------------------------------------------------------------------

method! {
    /// `plan_days(self, days, day_dt, compute_leaves=False, domain=None)`
    /// (resource_calendar.py:1028): the end of the first work interval of the
    /// ``days``-th work day counted from ``day_dt`` (the day of ``day_dt``
    /// included if it has work time after ``day_dt``), or, for a negative
    /// ``days``, the start of the last work interval of the ``abs(days)``-th
    /// work day counted backwards. ``days=0`` returns ``day_dt``.
    pub async fn plan_days(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let days: i64 = p.get("days", 0i64)?;
        let day_dt_value: Value = p.get("day_dt", Value::Null)?;
        let compute_leaves: bool = p.get("compute_leaves", false)?;
        let domain_value: Option<Value> = p.opt("domain")?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `revert = to_timezone(day_dt.tzinfo)`; the timezone of the
        // computation is the company timezone
        let (day_dt_instant, day_dt_tz_name) = split_aware_value(&day_dt_value)?;
        let company_tz_name = recs
            .env()
            .company()
            .await?
            .get("tz")
            .await?
            .as_str()
            .unwrap_or("UTC")
            .to_string();
        let day_dt = astimezone(recs.env(), &company_tz_name, day_dt_instant);

        // Python: `if days > 0:` — forwards
        if days > 0 {
            // Python: `found = set()`
            let mut found: Vec<NaiveDate> = Vec::new();
            for n in 0..100i64 {
                let dt = add_days(recs.env(), &company_tz_name, &day_dt, 14 * n);
                let window_end = add_days(recs.env(), &company_tz_name, &day_dt, 14 * (n + 1));
                // Python: `for start, stop, _meta in get_intervals(dt, dt + delta)[False]:`
                let intervals = window_intervals(
                    recs,
                    compute_leaves,
                    &dt,
                    &window_end,
                    &company_tz_name,
                    domain_value.clone(),
                    None,
                    None,
                )
                .await?;
                for (start, stop, _meta) in intervals.iter() {
                    let start_day = astimezone(recs.env(), &company_tz_name, start.with_timezone(&Utc).naive_utc()).date_naive();
                    if !found.contains(&start_day) {
                        found.push(start_day);
                    }
                    // Python: `if len(found) == days: return revert(stop)`
                    if found.len() as i64 == days {
                        return Ok(Ret::Value(aware_to_value(stop, &day_dt_tz_name)));
                    }
                }
            }
            return Ok(Ret::Value(v!(false)));
        }

        // Python: `if days < 0:` — backwards
        if days < 0 {
            let days = -days;
            let mut found: Vec<NaiveDate> = Vec::new();
            for n in 0..100i64 {
                let dt = add_days(recs.env(), &company_tz_name, &day_dt, -14 * n);
                let window_start = add_days(recs.env(), &company_tz_name, &day_dt, -14 * (n + 1));
                // Python: `for start, _stop, _meta in reversed(get_intervals(dt - delta, dt)[False]):`
                let intervals = window_intervals(
                    recs,
                    compute_leaves,
                    &window_start,
                    &dt,
                    &company_tz_name,
                    domain_value.clone(),
                    None,
                    None,
                )
                .await?;
                for (start, _stop, _meta) in intervals.iter_rev() {
                    let start_day = astimezone(recs.env(), &company_tz_name, start.with_timezone(&Utc).naive_utc()).date_naive();
                    if !found.contains(&start_day) {
                        found.push(start_day);
                    }
                    // Python: `if len(found) == days: return revert(start)`
                    if found.len() as i64 == days {
                        return Ok(Ret::Value(aware_to_value(start, &day_dt_tz_name)));
                    }
                }
            }
            return Ok(Ret::Value(v!(false)));
        }

        // Python: `return revert(day_dt)`
        Ok(Ret::Value(aware_to_value(&day_dt, &day_dt_tz_name)))
    }
}
