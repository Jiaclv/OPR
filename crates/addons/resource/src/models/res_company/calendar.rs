//! Port of `odoo/addons/resource/models/resource_calendar.py` (unit
//! resource-mdl-res_company), head part: the `resource.calendar` model — its
//! class head (meta, fields), the helpers and cleanup of the attendances, the
//! compute methods, the overrides of `create` / `write` and the
//! default-attendance hook (Python lines 1-312, plus `_get_default_attendance_ids`
//! at :879).
//!
//! The computation API (`_attendance_intervals_batch` … `_get_unusual_days`,
//! `_works_on_date`, `_get_attendances_by_date`, `get_attendances`) lives in
//! [`super::calendar_intervals`]; the external API (`get_work_hours_count`,
//! `get_work_duration_data`, `plan_hours`, `plan_days`) lives in
//! [`super::calendar_external`]. The pure scheduling core is
//! [`super::intervals`].

use chrono::Duration as ChronoDuration;
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, IndexSpec, SelectionSpec};
// `use odoo_orm::method;` also brings the `method!` macro into scope (it is
// `#[macro_export]`ed at the crate root).
use odoo_orm::method;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use odoo_tools::float_utils::float_compare;

use super::calendar_external;
use super::calendar_intervals;

/// `resource.calendar` (resource_calendar.py:21): the working schedule
/// ("Working Time") of resources.
pub struct ResourceCalendar;

impl ModelDef for ResourceCalendar {
    fn module(&self) -> &'static str {
        "resource"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'resource.calendar'`, `_description = "Resource Working Time"`
        ModelMeta::new("resource.calendar").description("Resource Working Time")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // resource_calendar.py:56
            FieldDef::char("name").required(true),
            // :57
            FieldDef::boolean("active")
                .string("Active")
                .default(v!(true))
                .help("If the active field is set to false, it will allow you to hide the Working Time without removing it."),
            // :59
            FieldDef::one2many("attendance_ids", "resource.calendar.attendance", "calendar_id")
                .string("Working Time")
                .precompute(true)
                .compute("_compute_attendance_ids")
                .store(true)
                .readonly(false)
                .copy(true),
            // :62 — `domain=lambda self: [('id', 'in', self.env.companies.ids)]`
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .domain(DomainSpec::Callable(std::sync::Arc::new(
                    |recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut odoo_orm::method::MethodCtx| {
                        Box::pin(async move {
                            let companies = recs.env().companies().await?;
                            let ids = companies.ids().iter().filter_map(Id::as_i64).collect::<Vec<_>>();
                            Ok(Ret::Value(v!([v!(["id", "in", ids])])))
                        })
                    },
                )))
                .default("_default_company_id")
                .index(IndexSpec::BTreeNotNull),
            // :65
            FieldDef::many2one("country_id", "res.country").related("company_id.country_id"),
            // :66
            FieldDef::char("country_code").related("country_id.code").depends(&["country_id"]),
            // :67
            FieldDef::one2many("leave_ids", "resource.calendar.leaves", "calendar_id").string("Time Off"),
            // :69
            FieldDef::float("full_time_required_hours")
                .string("Full Time Equivalent")
                .compute("_compute_full_time_required_hours")
                .store(true)
                .readonly(false)
                .help("Number of hours to work on the company schedule to be considered as fulltime."),
            // :73
            FieldDef::one2many("global_leave_ids", "resource.calendar.leaves", "calendar_id")
                .string("Global Time Off")
                .compute("_compute_global_leave_ids")
                .store(true)
                .readonly(false)
                .domain("[('resource_id', '=', False)]"),
            // :78
            FieldDef::float("days_per_week")
                .string("Days per Week")
                .compute("_compute_days_per_week")
                .store(true)
                .digits((10, 5))
                .readonly(false)
                .copy(false),
            // :79
            FieldDef::float("hours_per_day")
                .string("Average Hour per Day")
                .store(true)
                .compute("_compute_hours_per_day")
                .digits((10, 5))
                .readonly(false)
                .help("Average hours per day a resource is supposed to work with this calendar.")
                .copy(false),
            // :81
            FieldDef::float("hours_per_week")
                .string("Hours per Week")
                .compute("_compute_hours_per_week")
                .store(true)
                .digits((10, 5))
                .readonly(false)
                .copy(false),
            // :84
            FieldDef::boolean("is_fulltime").compute("_compute_is_fulltime").string("Is Full Time"),
            // :85
            FieldDef::integer("work_resources_count").string("Work Resources count").compute("_compute_work_resources_count"),
            // :86
            FieldDef::float("work_time_rate")
                .string("Work Time Rate")
                .compute("_compute_work_time_rate")
                .store(true)
                .help("Work time rate versus the full time working schedule: above 100 % when working more than the full time."),
            // :88
            FieldDef::selection(
                "calendar_type",
                SelectionSpec::Static(vec![
                    ("fixed".into(), "Fixed".into()),
                    ("variable".into(), "Variable".into()),
                    ("undefined".into(), "Undefined".into()),
                ]),
            )
            .string("Calendar Type")
            .default(v!("fixed"))
            .required(true)
            .help(
                "\n    - Fixed: a weekly attendance pattern that repeats identically every week.\n    \
                 - Variable: attendances set on specific dates rather than a repeating weekly pattern, such as a one-off schedule or a multi-week rotation.\n    \
                 - Undefined: no predefined slots at all. The resource can work whenever it wants, optionally up to an hours target.\n        ",
            ),
            // :98
            FieldDef::many2one("reference_calendar_id", "resource.calendar")
                .string("Reference Calendar")
                .index(IndexSpec::BTreeNotNull)
                .check_company(true)
                .help("Reference working hours used to compute the full-time equivalent."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("default_get", calendar_default_get).model(),
            Method::new("copy_data", calendar_copy_data),
            // the `default=lambda self: self.env.company` of `company_id`
            // (resource_calendar.py:64, between copy_data and _is_flexible)
            Method::new("_default_company_id", calendar_default_company_id),
            Method::new("_is_flexible", calendar_is_flexible),
            Method::new("_is_fully_flexible", calendar_is_fully_flexible),
            Method::new("_is_duration_based", calendar_is_duration_based),
            Method::new("_get_attendances_to_unlink", calendar_get_attendances_to_unlink),
            Method::new("_convert_single_occurrence_recurrencies", calendar_convert_single_occurrence_recurrencies),
            Method::new("_clean_excluded_occurrences", calendar_clean_excluded_occurrences),
            Method::new("_calendar_clean_up", calendar_clean_up),
            // === COMPUTE METHODS (resource_calendar.py:199-297) ===
            Method::new("_compute_full_time_required_hours", calendar_compute_full_time_required_hours).depends(&[
                "reference_calendar_id.hours_per_week",
                "hours_per_week",
                "company_id.resource_calendar_id.hours_per_week",
            ]),
            Method::new("_compute_attendance_ids", calendar_compute_attendance_ids).depends(&["company_id", "calendar_type"]),
            Method::new("_compute_global_leave_ids", calendar_compute_global_leave_ids).depends(&["company_id"]),
            Method::new("_compute_days_per_week", calendar_compute_days_per_week)
                .depends(&["attendance_ids.dayofweek", "calendar_type"]),
            Method::new("_compute_hours_per_day", calendar_compute_hours_per_day).depends(&["days_per_week", "hours_per_week"]),
            Method::new("_compute_hours_per_week", calendar_compute_hours_per_week)
                .depends(&["attendance_ids.duration_hours", "calendar_type"]),
            Method::new("_compute_work_resources_count", calendar_compute_work_resources_count),
            // @api.constrains('hours_per_week', 'hours_per_day')
            Method::new("_verify_hours", calendar_verify_hours).constrains(&["hours_per_week", "hours_per_day"]),
            Method::new("_compute_is_fulltime", calendar_compute_is_fulltime)
                .depends(&["hours_per_week", "full_time_required_hours"]),
            Method::new("_compute_work_time_rate", calendar_compute_work_time_rate)
                .depends(&["hours_per_week", "full_time_required_hours"]),
            Method::new("is_calendar_referenced", calendar_is_calendar_referenced),
            // === OVERRIDES (resource_calendar.py:303-312) ===
            // @api.model_create_multi
            Method::new("create", calendar_create).create_multi(),
            Method::new("write", calendar_write),
            // === COMPUTATION API (resource_calendar.py:318-891,
            //     calendar_intervals.rs) ===
            Method::new("_attendance_intervals_batch", calendar_intervals::attendance_intervals_batch),
            Method::new("_handle_flexible_leave_interval", calendar_intervals::handle_flexible_leave_interval),
            Method::new("_leave_intervals", calendar_intervals::leave_intervals),
            Method::new("_leave_intervals_batch", calendar_intervals::leave_intervals_batch),
            Method::new("_work_intervals_batch", calendar_intervals::work_intervals_batch),
            Method::new("_unavailable_intervals", calendar_intervals::unavailable_intervals),
            Method::new("_unavailable_intervals_batch", calendar_intervals::unavailable_intervals_batch),
            Method::new("_get_attendance_intervals_days_data", calendar_intervals::get_attendance_intervals_days_data),
            Method::new("_get_reference_hours_per_day", calendar_intervals::get_reference_hours_per_day),
            Method::new("_get_closest_work_time", calendar_intervals::get_closest_work_time),
            Method::new("_get_unusual_days", calendar_intervals::get_unusual_days),
            Method::new("_get_default_attendance_ids", calendar_get_default_attendance_ids),
            // === EXTERNAL API (resource_calendar.py:897-1080,
            //     calendar_external.rs) ===
            Method::new("get_work_hours_count", calendar_external::get_work_hours_count),
            Method::new("get_work_duration_data", calendar_external::get_work_duration_data),
            Method::new("plan_hours", calendar_external::plan_hours),
            Method::new("plan_days", calendar_external::plan_days),
            // === CALENDAR EDITOR (resource_calendar.py:1082-1169,
            //     calendar_intervals.rs) ===
            Method::new("_works_on_date", calendar_intervals::works_on_date),
            Method::new("_get_attendances_by_date", calendar_intervals::get_attendances_by_date),
            Method::new("get_attendances", calendar_intervals::get_attendances),
        ]
    }
}

// ---------------------------------------------------------------------------
// Shared helpers of the calendar methods.
// ---------------------------------------------------------------------------

/// Python truthiness of a float (`0.0` is falsy).
pub(crate) fn float_is_truthy(value: f64) -> bool {
    value != 0.0
}

/// Python `recordset.id` (fields_misc.py:110): `False` for the empty
/// recordset (the port's `None`), the id of a singleton, a `ValueError` for
/// more.
pub(crate) fn id_of(recs: &Records) -> OdooResult<Option<i64>> {
    match recs.len() {
        0 => Ok(None),
        1 => Ok(recs.id()?.as_i64()),
        _ => Err(OdooError::internal(format!("Expected singleton: {recs}"))),
    }
}

/// `float(field)` for the Float fields of the calendar: `False` (the unset
/// value of the port's cache) counts as 0, like Python's `float(False)`.
pub(crate) fn f64_of(value: &Value) -> f64 {
    match value {
        Value::Float(f) => *f,
        Value::Int(i) => *i as f64,
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

/// A `Ret` that must carry a value.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what}() did not return a value"))),
    }
}

/// A `Ret` that must carry a dict.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    ret_value(ret, what)?
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("{what}() did not return a dict")))
}

/// A `Ret` that must carry a recordset.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what}() did not return a recordset"))),
    }
}

// ---------------------------------------------------------------------------
// Helpers and cleanup of the attendances (resource_calendar.py:105-193).
// ---------------------------------------------------------------------------

/// `_has_single_remaining_occurrence(att)` (resource_calendar.py:145): the
/// recurrent attendance has no visible occurrence left besides its first one.
pub async fn has_single_remaining_occurrence(att: &Records) -> OdooResult<bool> {
    // Python: `if not att.recurrency or not att.date or att.recurrency_end_type == 'forever': return False`
    if !att.get("recurrency").await?.is_truthy()
        || !att.get("date").await?.is_truthy()
        || att.get("recurrency_end_type").await?.as_str() == Some("forever")
    {
        return Ok(false);
    }
    // Python: `excluded = set(att.recurrency_excluded_occurences or [])`
    let excluded = att.get("recurrency_excluded_occurences").await?;
    let excluded: Vec<String> = excluded
        .as_slice()
        .map(|items| items.iter().filter_map(|item| item.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    // Python: `delta = timedelta(**{att.recurrency_type: att.recurrency_interval})`
    let interval = att.get("recurrency_interval").await?.to_i64().unwrap_or(0);
    let recurrency_type = att.get("recurrency_type").await?.as_str().unwrap_or_default().to_string();
    let delta = match recurrency_type.as_str() {
        "days" => ChronoDuration::days(interval),
        "weeks" => ChronoDuration::weeks(interval),
        _ => return Err(OdooError::internal(format!("timedelta() got an unexpected keyword argument {recurrency_type:?}"))),
    };
    // Python: `current = att.date + delta` … `while current <= att.recurrency_until:`
    let mut current = att
        .get("date")
        .await?
        .as_date()
        .ok_or_else(|| OdooError::internal("attendance date is not a date"))?;
    let until = att
        .get("recurrency_until")
        .await?
        .as_date()
        .ok_or_else(|| OdooError::internal("attendance recurrency_until is not a date"))?;
    while current <= until {
        // Python: `if fields.Date.to_string(current) not in excluded: return False`
        let current_string = current.format("%Y-%m-%d").to_string();
        if !excluded.iter().any(|d| d == &current_string) {
            return Ok(false);
        }
        current += delta;
    }
    Ok(true)
}

method! {
    /// `_is_flexible(self)` (resource_calendar.py:105): whether this calendar
    /// is flexible, i.e. of type ``undefined``: it has no attendance lines and
    /// the resource may work whenever it wants, optionally up to the
    /// ``hours_per_week`` / ``hours_per_day`` targets (see `_is_fully_flexible`).
    pub async fn calendar_is_flexible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `return self.calendar_type == 'undefined'`
        let is_flexible = recs.get("calendar_type").await?.as_str() == Some("undefined");
        Ok(Ret::Value(v!(is_flexible)))
    }
}

method! {
    /// `_is_fully_flexible(self)` (resource_calendar.py:112): whether this
    /// calendar is flexible (see `_is_flexible`) and has no hours target
    /// either (``hours_per_week`` and ``hours_per_day`` both zero). A fully
    /// flexible resource is considered working during the whole requested
    /// period.
    pub async fn calendar_is_fully_flexible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `return self._is_flexible() and not self.hours_per_week and not self.hours_per_day`
        let flexible = ret_value(recs.call("_is_flexible", &[], &Object::new()).await?, "_is_flexible")?;
        let is_fully_flexible = flexible.is_truthy()
            && !recs.get("hours_per_week").await?.is_truthy()
            && !recs.get("hours_per_day").await?.is_truthy();
        Ok(Ret::Value(v!(is_fully_flexible)))
    }
}

method! {
    /// `_is_duration_based(self)` (resource_calendar.py:119): whether every
    /// attendance line of this calendar is duration-based.
    pub async fn calendar_is_duration_based(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `return self.attendance_ids and all(self.attendance_ids.mapped('duration_based'))`
        // — Python returns the empty recordset when there is no attendance; the
        // port always returns a bool with the same truthiness.
        let attendance_ids = recs.recs("attendance_ids").await?;
        let is_duration_based = if !attendance_ids.is_empty() {
            attendance_ids.mapped("duration_based").await?.iter().all(Value::is_truthy)
        } else {
            false
        };
        Ok(Ret::Value(v!(is_duration_based)))
    }
}

method! {
    /// `_get_attendances_to_unlink(self, next_calendar_type=None)`
    /// (resource_calendar.py:124): the attendances that do not fit the
    /// calendar's ``calendar_type`` (or ``next_calendar_type`` when given),
    /// and must be dropped:
    ///
    /// - ``fixed``: attendances with a date (fixed calendars use undated
    ///   weekly lines);
    /// - ``undefined``: every attendance (flexible calendars have no
    ///   predefined slots);
    /// - ``variable``: attendances without a date (variable calendars use
    ///   dated lines).
    pub async fn calendar_get_attendances_to_unlink(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let next_calendar_type: Option<String> = p.opt("next_calendar_type")?;
        p.done()?;
        let next = next_calendar_type.filter(|calendar_type| !calendar_type.is_empty());
        // Python: `return self.attendance_ids.filtered(to_unlink)`
        let attendance_ids = recs.recs("attendance_ids").await?;
        let to_unlink = attendance_ids
            .filtered(|attendance| {
                let next = next.clone();
                Box::pin(async move {
                    // Python: `calendar_type = next_calendar_type or attendance.calendar_id.calendar_type`
                    let calendar_type = match &next {
                        Some(calendar_type) => calendar_type.clone(),
                        None => attendance
                            .recs("calendar_id")
                            .await?
                            .get("calendar_type")
                            .await?
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    };
                    // Python: `if calendar_type == 'undefined': return True`
                    if calendar_type == "undefined" {
                        return Ok(true);
                    }
                    // Python: `bool(attendance.date) if calendar_type == 'fixed' else not attendance.date`
                    let date = attendance.get("date").await?;
                    Ok(if calendar_type == "fixed" { date.is_truthy() } else { !date.is_truthy() })
                })
            })
            .await?;
        Ok(to_unlink.into())
    }
}

method! {
    /// `_convert_single_occurrence_recurrencies(self)`
    /// (resource_calendar.py:143): convert recurrent attendances with only one
    /// visible occurrence into ad-hoc attendances.
    pub async fn calendar_convert_single_occurrence_recurrencies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `single_occurrence = self.attendance_ids.filtered(_has_single_remaining_occurrence)`
        let attendance_ids = recs.recs("attendance_ids").await?;
        let single_occurrence = attendance_ids
            .filtered(|att| Box::pin(async move { Ok(has_single_remaining_occurrence(att).await?) }))
            .await?;
        // Python: `single_occurrence.write({'recurrency': False, 'recurrency_excluded_occurences': False})`
        single_occurrence
            .write(vals! {"recurrency": false, "recurrency_excluded_occurences": null})
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_clean_excluded_occurrences(self)` (resource_calendar.py:160): remove
    /// stale or duplicate entries from ``recurrency_excluded_occurences``.
    ///
    /// Removes dates before the attendance start, dates past
    /// ``recurrency_until``, dates that don't fall on a valid recurrency
    /// occurrence, and duplicates — in a single pass per attendance.
    pub async fn calendar_clean_excluded_occurrences(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let attendance_ids = recs.recs("attendance_ids").await?;
        // Python: `filtered(lambda a: a.recurrency and a.recurrency_excluded_occurences and a.date)`
        let candidates = attendance_ids
            .filtered(|att| {
                Box::pin(async move {
                    Ok(att.get("recurrency").await?.is_truthy()
                        && att.get("recurrency_excluded_occurences").await?.is_truthy()
                        && att.get("date").await?.is_truthy())
                })
            })
            .await?;
        for att in candidates.iter() {
            // Python: `date_str = fields.Date.to_string(att.date)`
            let date = att
                .get("date")
                .await?
                .as_date()
                .ok_or_else(|| OdooError::internal("attendance date is not a date"))?;
            let date_string = date.format("%Y-%m-%d").to_string();
            // Python: `until_str = fields.Date.to_string(att.recurrency_until) if att.recurrency_end_type != 'forever' else None`
            let end_type = att.get("recurrency_end_type").await?.as_str().unwrap_or_default().to_string();
            let until_string = if end_type != "forever" {
                Some(
                    att.get("recurrency_until")
                        .await?
                        .as_date()
                        .ok_or_else(|| OdooError::internal("attendance recurrency_until is not a date"))?
                        .format("%Y-%m-%d")
                        .to_string(),
                )
            } else {
                None
            };
            let interval = att.get("recurrency_interval").await?.to_i64().unwrap_or(0);
            let recurrency_type = att.get("recurrency_type").await?.as_str().unwrap_or_default().to_string();
            // Python: `seen = set(); cleaned = []`
            let mut seen: Vec<String> = Vec::new();
            let mut cleaned: Vec<Value> = Vec::new();
            let excluded = att.get("recurrency_excluded_occurences").await?;
            if let Some(items) = excluded.as_slice() {
                for d in items {
                    let Some(d_string) = d.as_str() else { continue };
                    // Python: `if d < date_str or (until_str and d > until_str) or d in seen: continue`
                    if d_string < date_string.as_str()
                        || until_string.as_deref().is_some_and(|until| d_string > until)
                        || seen.iter().any(|s| s == d_string)
                    {
                        continue;
                    }
                    // Python: `diff_days = (fields.Date.from_string(d) - att.date).days`
                    let Some(d_date) = odoo::value::parse_date(d_string) else { continue };
                    let diff_days = (d_date - date).num_days();
                    // Python: `if att.recurrency_type == 'days' and diff_days % att.recurrency_interval: continue`
                    if recurrency_type == "days" && diff_days % interval != 0 {
                        continue;
                    }
                    // Python: `if att.recurrency_type == 'weeks' and (diff_days % 7 or (diff_days // 7) % att.recurrency_interval): continue`
                    if recurrency_type == "weeks" && (diff_days % 7 != 0 || (diff_days / 7) % interval != 0) {
                        continue;
                    }
                    seen.push(d_string.to_string());
                    cleaned.push(d.clone());
                }
            }
            // Python: `if cleaned != att.recurrency_excluded_occurences: att.recurrency_excluded_occurences = cleaned`
            let excluded_items = excluded.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            if cleaned != excluded_items {
                att.set("recurrency_excluded_occurences", Value::from_vec(cleaned)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_calendar_clean_up(self)` (resource_calendar.py:185): clean up the
    /// attendances of the calendars in ``self`` (all calendars when ``self``
    /// is empty): drop lines not matching the calendar type, clean excluded
    /// occurrences and turn recurrences with a single remaining occurrence
    /// into one-off attendances.
    pub async fn calendar_clean_up(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `calendars = self or self.search([])`
        let calendars = if recs.is_empty() {
            recs.search(&v!([]), 0, None, None).await?
        } else {
            recs.clone()
        };
        // Python: `calendars._get_attendances_to_unlink().unlink()`
        ret_records(calendars.call("_get_attendances_to_unlink", &[], &Object::new()).await?, "_get_attendances_to_unlink")?
            .unlink()
            .await?;
        // Python: `calendars._clean_excluded_occurrences()`
        calendars.call("_clean_excluded_occurrences", &[], &Object::new()).await?;
        // Python: `calendars._convert_single_occurrence_recurrencies()`
        calendars.call("_convert_single_occurrence_recurrencies", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Compute methods (resource_calendar.py:199-297).
// ---------------------------------------------------------------------------

method! {
    /// `_compute_full_time_required_hours(self)` (resource_calendar.py:200):
    /// a calendar without reference nor company, or the default calendar of
    /// its company, is its own full time. In a form, the calendar is a new
    /// record: compare the reference with its origin.
    pub async fn calendar_compute_full_time_required_hours(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            // Python: `ref_calendar = calendar.reference_calendar_id or calendar.company_id.resource_calendar_id`
            let reference = calendar.recs("reference_calendar_id").await?;
            let ref_calendar = if reference.is_empty() {
                calendar.recs("company_id").await?.recs("resource_calendar_id").await?
            } else {
                reference
            };
            // Python: `if ref_calendar and ref_calendar != calendar._origin:`
            if !ref_calendar.is_empty() && ref_calendar != calendar.origin() {
                // Python: `calendar.full_time_required_hours = ref_calendar.hours_per_week`
                calendar.set("full_time_required_hours", f64_of(&ref_calendar.get("hours_per_week").await?)).await?;
            } else {
                // Python: `calendar.full_time_required_hours = calendar.hours_per_week`
                calendar.set("full_time_required_hours", f64_of(&calendar.get("hours_per_week").await?)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_attendance_ids(self)` (resource_calendar.py:211): a new fixed
    /// calendar gets the default attendance lines of its company (or the
    /// generic Monday-Friday ones).
    pub async fn calendar_compute_attendance_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            // Python: `calendar_changed = calendar._origin and calendar._origin.company_id != calendar.company_id`
            let origin = calendar.origin();
            let calendar_changed = !origin.is_empty() && origin.get("company_id").await? != calendar.get("company_id").await?;
            // Python: `if (not calendar.id or calendar_changed) and calendar.calendar_type == "fixed" and not calendar.attendance_ids:`
            let is_new = !calendar.id()?.is_truthy();
            if (is_new || calendar_changed)
                && calendar.get("calendar_type").await?.as_str() == Some("fixed")
                && !calendar.get("attendance_ids").await?.is_truthy()
            {
                // Python: `calendar.attendance_ids = calendar._get_default_attendance_ids(calendar.company_id)`
                let company = calendar.recs("company_id").await?;
                let default = calendar
                    .call("_get_default_attendance_ids", &[company.id()?.to_value()], &Object::new())
                    .await?;
                calendar.set("attendance_ids", ret_value(default, "_get_default_attendance_ids")?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_global_leave_ids(self)` (resource_calendar.py:218): a
    /// calendar without company (or whose company changed) copies the global
    /// leaves of the default calendar of its company.
    pub async fn calendar_compute_global_leave_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.filtered(lambda c: not c._origin or c._origin.company_id != c.company_id)`
        let targets = recs
            .filtered(|calendar| {
                Box::pin(async move {
                    let origin = calendar.origin();
                    Ok(origin.is_empty() || origin.get("company_id").await? != calendar.get("company_id").await?)
                })
            })
            .await?;
        for calendar in targets.iter() {
            // Python: `calendar.update({'global_leave_ids': [(5, 0, 0)] + [
            //     (0, 0, leave._copy_leave_vals()) for leave in calendar.company_id.resource_calendar_id.global_leave_ids]})`
            let mut commands = vec![v!([5, 0, 0])];
            let global_leave_ids = calendar
                .recs("company_id")
                .await?
                .recs("resource_calendar_id")
                .await?
                .recs("global_leave_ids")
                .await?;
            for leave in global_leave_ids.iter() {
                let vals = ret_value(leave.call("_copy_leave_vals", &[], &Object::new()).await?, "_copy_leave_vals")?;
                commands.push(v!([0, 0, vals]));
            }
            calendar.update(vals! {"global_leave_ids": Value::from_vec(commands)}).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_days_per_week(self)` (resource_calendar.py:226): the number
    /// of distinct work days of a fixed calendar (variable/undefined calendars
    /// don't have a reliable attendance pattern to derive this from — the user
    /// sets it directly instead).
    pub async fn calendar_compute_days_per_week(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            // Python: `if calendar.calendar_type != 'fixed': continue`
            if calendar.get("calendar_type").await?.as_str() != Some("fixed") {
                continue;
            }
            // Python: `attendances = calendar.attendance_ids.filtered(lambda a: a._is_work_period())`
            let attendances = work_period_attendances(&calendar.recs("attendance_ids").await?).await?;
            // Python: `calendar.days_per_week = len(set(attendances.mapped('dayofweek')))`
            let dayofweek = attendances.mapped("dayofweek").await?;
            let mut seen: Vec<Value> = Vec::new();
            for value in dayofweek {
                if !seen.contains(&value) {
                    seen.push(value);
                }
            }
            calendar.set("days_per_week", seen.len() as f64).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_hours_per_day(self)` (resource_calendar.py:236): the average
    /// hours per day of the calendar.
    pub async fn calendar_compute_hours_per_day(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            // Python: `calendar.hours_per_day = calendar.hours_per_week / calendar.days_per_week if calendar.days_per_week else 0`
            let hours_per_week = f64_of(&calendar.get("hours_per_week").await?);
            let days_per_week = f64_of(&calendar.get("days_per_week").await?);
            let hours_per_day = if float_is_truthy(days_per_week) { hours_per_week / days_per_week } else { 0.0 };
            calendar.set("hours_per_day", hours_per_day).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_hours_per_week(self)` (resource_calendar.py:241): compute the
    /// average hours per week (the sum of the work-period hours of a fixed
    /// calendar; variable/undefined calendars are set directly by the user).
    pub async fn calendar_compute_hours_per_week(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            // Python: `if calendar.calendar_type != 'fixed': continue` — see
            // _compute_days_per_week
            if calendar.get("calendar_type").await?.as_str() != Some("fixed") {
                continue;
            }
            // Python: `attendances = calendar.attendance_ids.filtered(lambda a: a._is_work_period())`
            let attendances = work_period_attendances(&calendar.recs("attendance_ids").await?).await?;
            // Python: `calendar.hours_per_week = sum(attendances.mapped('duration_hours'))`
            let hours: f64 = attendances.mapped("duration_hours").await?.iter().map(f64_of).sum();
            calendar.set("hours_per_week", hours).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_work_resources_count(self)` (resource_calendar.py:250): the
    /// number of resources working with each calendar.
    pub async fn calendar_compute_work_resources_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `resources_per_calendar = dict(self.env['resource.resource']._read_group(
        //     domain=[('calendar_id', 'in', self.ids)], groupby=['calendar_id'], aggregates=['__count']))`
        let ids = recs.ids().iter().filter_map(Id::as_i64).collect::<Vec<_>>();
        let domain = v!([v!(["calendar_id", "in", ids])]);
        let rows = recs
            .model("resource.resource")
            ._read_group(
                &domain,
                &["calendar_id".to_string()],
                &["__count".to_string()],
                &[],
                0,
                None,
                None,
            )
            .await?;
        // Python: a dict keyed by the calendar recordset; the port keys by id.
        let mut counts: Vec<(i64, i64)> = Vec::new();
        for row in &rows {
            let Some(parts) = row.as_slice() else { continue };
            let key = parts.first();
            let Some(id) = key.and_then(Value::as_i64).or_else(|| {
                key.and_then(Value::as_slice).and_then(|slice| slice.first()).and_then(Value::as_i64)
            }) else {
                continue;
            };
            let count = parts.get(1).and_then(Value::as_i64).unwrap_or(0);
            counts.push((id, count));
        }
        for calendar in recs.iter() {
            // Python: `calendar.work_resources_count = resources_per_calendar.get(calendar, 0)`
            let calendar_id = calendar.id()?.as_i64();
            let count = counts
                .iter()
                .find(|(key, _)| Some(*key) == calendar_id)
                .map(|(_, count)| *count)
                .unwrap_or(0);
            calendar.set("work_resources_count", count).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_verify_hours(self)` (resource_calendar.py:259): the hours targets of
    /// a non-fixed calendar must be within their bounds (fixed calendars
    /// derive these from their attendance lines, always valid by
    /// construction).
    pub async fn calendar_verify_hours(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            // Python: `if calendar.calendar_type == 'fixed': continue`
            if calendar.get("calendar_type").await?.as_str() == Some("fixed") {
                continue;
            }
            let hours_per_week = f64_of(&calendar.get("hours_per_week").await?);
            let hours_per_day = f64_of(&calendar.get("hours_per_day").await?);
            if hours_per_week < 0.0 || hours_per_week > 168.0 {
                return Err(OdooError::validation("Hours per week must be between 0 and 168."));
            }
            if hours_per_day < 0.0 || hours_per_day > 24.0 {
                return Err(OdooError::validation("Average hours per day must be between 0 and 24."));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_fulltime(self)` (resource_calendar.py:270): whether the
    /// calendar works at least its full-time equivalent.
    pub async fn calendar_compute_is_fulltime(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            let hours_per_week = f64_of(&calendar.get("hours_per_week").await?);
            let full_time_required_hours = f64_of(&calendar.get("full_time_required_hours").await?);
            // Python: `calendar.is_fulltime = float_compare(calendar.hours_per_week, calendar.full_time_required_hours, 3) >= 0`
            let is_fulltime = float_compare(hours_per_week, full_time_required_hours, Some(3), None)? >= 0;
            calendar.set("is_fulltime", is_fulltime).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_work_time_rate(self)` (resource_calendar.py:275): the work
    /// time rate versus the full time working schedule.
    pub async fn calendar_compute_work_time_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            let hours_per_week = f64_of(&calendar.get("hours_per_week").await?);
            let full_time_required_hours = f64_of(&calendar.get("full_time_required_hours").await?);
            // Python: `if calendar.full_time_required_hours: ... else: calendar.work_time_rate = 1.0`
            let work_time_rate = if float_is_truthy(full_time_required_hours) {
                hours_per_week / full_time_required_hours
            } else {
                1.0
            };
            calendar.set("work_time_rate", work_time_rate).await?;
        }
        Ok(Ret::None)
    }
}

/// `attendances.filtered(lambda a: a._is_work_period())`
/// (resource_calendar.py:232, :247): the attendances that count as work time.
pub(crate) async fn work_period_attendances(attendance_ids: &Records) -> OdooResult<Records> {
    attendance_ids
        .filtered(|attendance| {
            Box::pin(async move {
                Ok(ret_value(attendance.call("_is_work_period", &[], &Object::new()).await?, "_is_work_period")?.is_truthy())
            })
        })
        .await
}

method! {
    /// `is_calendar_referenced(self)` (resource_calendar.py:282): whether any
    /// stored many2one field of a non-abstract model (other than the
    /// ``resource.calendar*`` models) points to this calendar. Searches as
    /// superuser.
    pub async fn calendar_is_calendar_referenced(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let self_id = recs.id()?.to_value();
        // Python: `relations = self.env['ir.model.fields'].sudo().search([...])`
        let relations = recs
            .model("ir.model.fields")
            .sudo(true)
            .search(
                &v!([
                    v!(["ttype", "=", "many2one"]),
                    v!(["store", "=", true]),
                    v!(["model", "not ilike", "resource.calendar"]),
                    v!(["model_id.abstract", "=", false]),
                    v!(["relation", "=", "resource.calendar"]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        for field in relations.iter() {
            // Python: `count = self.env[field.model].sudo().search_count([(field.name, '=', self.id)], limit=1)`
            let model = field.get("model").await?.as_str().unwrap_or_default().to_string();
            let fname = field.get("name").await?.as_str().unwrap_or_default().to_string();
            let count = recs
                .model(&model)
                .sudo(true)
                .search_count(&v!([v!([fname, "=", self_id.clone()])]), Some(1))
                .await?;
            if count != 0 {
                return Ok(Ret::Value(v!(true)));
            }
        }
        Ok(Ret::Value(v!(false)))
    }
}

// ---------------------------------------------------------------------------
// Overrides (resource_calendar.py:303-312).
// ---------------------------------------------------------------------------

method! {
    /// `create(self, vals_list)` (resource_calendar.py:304): create the
    /// calendars, then drop the attendance lines that do not fit their
    /// calendar type.
    pub async fn calendar_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        // Python: `calendars = super().create(vals_list)`
        let calendars = ret_records(cx.call_super(recs, args, kwargs).await?, "create")?;
        // Python: `calendars._get_attendances_to_unlink().unlink()`
        ret_records(calendars.call("_get_attendances_to_unlink", &[], &Object::new()).await?, "_get_attendances_to_unlink")?
            .unlink()
            .await?;
        Ok(calendars.into())
    }
}

method! {
    /// `write(self, vals)` (resource_calendar.py:309): update the calendars,
    /// then drop the attendance lines that do not fit their calendar type.
    pub async fn calendar_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        // Python: `res = super().write(vals)`
        let res = cx.call_super(recs, args, kwargs).await?;
        // Python: `self._get_attendances_to_unlink().unlink()`
        ret_records(recs.call("_get_attendances_to_unlink", &[], &Object::new()).await?, "_get_attendances_to_unlink")?
            .unlink()
            .await?;
        Ok(res)
    }
}

// ---------------------------------------------------------------------------
// The default-attendance hook (resource_calendar.py:879).
// ---------------------------------------------------------------------------

method! {
    /// `_get_default_attendance_ids(self, company_id=None)`
    /// (resource_calendar.py:879): return ``attendance_ids`` commands copying
    /// the attendances of the company's fixed calendar, or, by default, 5
    /// duration-based days of 8 hours (Monday to Friday).
    ///
    /// The ``company_id`` argument is the id of a ``res.company`` record (the
    /// Python passes the recordset; it crosses the dynamic calls as its id).
    pub async fn calendar_get_default_attendance_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_id: Option<Value> = p.opt("company_id")?;
        p.done()?;
        let clear = v!([5, 0, 0]);
        if let Some(company_id) = company_id.filter(|id| id.is_truthy()) {
            let company = recs.model("res.company").browse(vec![Id::from_value(&company_id)?]);
            let calendar = company.recs("resource_calendar_id").await?;
            // Python: `if company_id and company_id.resource_calendar_id.calendar_type == "fixed" and (attendances := company_id.resource_calendar_id.attendance_ids):`
            if calendar.get("calendar_type").await?.as_str() == Some("fixed") {
                let attendances = calendar.recs("attendance_ids").await?;
                if !attendances.is_empty() {
                    // Python: `[Command.clear()] + [Command.create(attendance) for attendance in attendances._to_dict()]`
                    let mut commands = vec![clear];
                    let dicts = ret_value(attendances.call("_to_dict", &[], &Object::new()).await?, "_to_dict")?;
                    for dict in dicts.as_slice().map(<[Value]>::to_vec).unwrap_or_default() {
                        commands.push(v!([0, 0, dict]));
                    }
                    return Ok(Ret::Value(Value::from_vec(commands)));
                }
            }
        }
        // Python: `[Command.clear()] + [Command.create({'dayofweek': str(dayofweek), 'duration_hours': 8, 'hour_from': 0, 'hour_to': 0}) for dayofweek in range(5)]`
        let mut commands = vec![clear];
        for dayofweek in 0..5i64 {
            commands.push(v!([0, 0, vals! {
                "dayofweek": dayofweek.to_string(),
                "duration_hours": 8,
                "hour_from": 0,
                "hour_to": 0,
            }]));
        }
        Ok(Ret::Value(Value::from_vec(commands)))
    }
}

// ---------------------------------------------------------------------------
// Overrides of the BaseModel helpers (resource_calendar.py:40, :46).
// ---------------------------------------------------------------------------

method! {
    /// `default_get(self, fields)` (resource_calendar.py:40): the default
    /// values of a calendar; the name falls back on the company's name.
    pub async fn calendar_default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // Python: `res = super().default_get(fields)` — the original arguments
        // are forwarded (they carry ``fields``)
        let mut res = ret_object(cx.call_super(recs, args, kwargs).await?, "default_get")?;
        // Python: `if not res.get('name') and res.get('company_id'):`
        let has_name = res.get("name").map(Value::is_truthy).unwrap_or(false);
        let company_id = res.get("company_id").cloned();
        if !has_name && company_id.as_ref().is_some_and(Value::is_truthy) {
            // Python: `res['name'] = self.env._('Working Hours of %s', self.env['res.company'].browse(res['company_id']).name)`
            let company_id = Id::from_value(company_id.as_ref().expect("checked above"))?;
            let company = recs.model("res.company").browse(vec![company_id]);
            let name = company.get("name").await?;
            res.insert(
                "name".to_string(),
                Value::from(format!("Working Hours of {}", name.as_str().unwrap_or_default())),
            );
        }
        Ok(Ret::Value(res.into()))
    }
}

method! {
    /// `copy_data(self, default=None)` (resource_calendar.py:46): the copy
    /// keeps the rates of the calendars the user sets directly (the rates of a
    /// fixed calendar are computed from its attendances).
    pub async fn calendar_copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _default: Option<Object> = p.opt("default")?;
        p.done()?;
        // Python: `vals_list = super().copy_data(default=default)`
        let vals_list = ret_value(cx.call_super(recs, args, kwargs).await?, "copy_data")?;
        let mut vals_list = vals_list.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        // Python: `for calendar, vals in zip(self, vals_list):`
        for (calendar, vals) in recs.iter().zip(vals_list.iter_mut()) {
            let Some(vals) = vals.as_object_mut() else { continue };
            // Python: `if vals.get('calendar_type', calendar.calendar_type) != 'fixed':`
            let calendar_type = match vals.get("calendar_type") {
                Some(value) => value.clone(),
                None => calendar.get("calendar_type").await?,
            };
            if calendar_type.as_str() != Some("fixed") {
                // Python: `vals.setdefault('days_per_week', calendar.days_per_week)`
                // `vals.setdefault('hours_per_week', calendar.hours_per_week)`
                if !vals.contains_key("days_per_week") {
                    vals.insert("days_per_week".to_string(), calendar.get("days_per_week").await?);
                }
                if !vals.contains_key("hours_per_week") {
                    vals.insert("hours_per_week".to_string(), calendar.get("hours_per_week").await?);
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(vals_list)))
    }
}

method! {
    /// `_default_company_id(self)` (resource_calendar.py:64): the default
    /// company of a calendar is the current company. The Python default is a
    /// lambda (`default=lambda self: self.env.company`), which the port
    /// registers as a model method.
    pub async fn calendar_default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env.company`
        let company = recs.env().company().await?;
        Ok(Ret::Value(company.id()?.to_value()))
    }
}
