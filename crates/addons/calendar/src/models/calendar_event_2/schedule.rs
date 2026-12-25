//! The schedule methods of `calendar.event` (`calendar_event.py:543-811`,
//! unit calendar-mdl-calendar_event_2): the stop/dates/duration trio with the
//! allday conventions, the closing-date constraint, the recurrence computes,
//! the Google Calendar URL, the busy-partner compute and the videocall
//! location source methods with the title-time parsing.
//!
//! `calendar.recurrence` belongs to another unit (dynamic calls); the pure
//! helpers live in `shared.rs` (`TIME_REGEX`, `babel_parse_time`, the url
//! stand-ins, `intervals_*`, `py_round`).

use chrono::{Duration, NaiveDateTime, Timelike as _};

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{
    babel_parse_time, context_or_user_tz_name, ids_of_value, intervals_from_events, intervals_overlap,
    origin_db_id, py_round, rec_ids_value, ret_records, ret_value, search_time_in_title, update_values,
    url_encode, DISCUSS_ROUTE, ParsedUrl,
};

/// `fields.Datetime.from_string(value).replace(hour=hour)`: the datetime of a
/// date/datetime `Value`, at the given hour.
fn value_at_hour(value: &Value, hour: u32) -> OdooResult<NaiveDateTime> {
    let parsed = odoo_orm::fields_temporal::datetime_to_datetime(value)?
        .ok_or_else(|| OdooError::internal(format!("expected a date/datetime, got {}", value.py_repr())))?;
    Ok(parsed.date().and_hms_opt(hour, 0, 0).expect("a plain hour is valid"))
}

method! {
    /// `_compute_stop(self)` (calendar_event.py:544): stop and duration fields
    /// both depends on the start field. But they also depends on each other.
    /// When start is updated, we want to update the stop datetime based on the
    /// *current* duration. In other words, we want: change start => keep the
    /// duration fixed and recompute stop accordingly. However, while computing
    /// stop, duration is marked to be recomputed. Calling `event.duration`
    /// would trigger its recomputation. To avoid this we manually mark the
    /// field as computed.
    pub async fn _compute_stop(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `duration_field = self._fields['duration']`
        //         `self.env.remove_to_compute(duration_field, self)`
        let duration_field = odoo_orm::fields::field_key(recs.model_name(), "duration");
        recs.env().remove_to_compute(&duration_field, recs)?;
        for event in recs.iter() {
            let start = event.get("start").await?;
            // Round the duration (in hours) to the minute to avoid weird
            // situations where the event stops at 4:19:59, later displayed as
            // 4:19.
            let stop = if start.is_truthy() {
                let start_dt = start
                    .as_datetime()
                    .ok_or_else(|| OdooError::internal(format!("event start is not a datetime: {}", start.py_repr())))?;
                let duration = event.get("duration").await?;
                let duration_hours = if duration.is_truthy() {
                    duration.to_f64().unwrap_or(1.0)
                } else {
                    // Python: `event.duration or 1.0`
                    1.0
                };
                let minutes = py_round(duration_hours * 60.0) as i64;
                let mut stop = start_dt + Duration::minutes(minutes);
                if event.get("allday").await?.is_truthy() {
                    stop -= Duration::seconds(1);
                }
                Value::Datetime(stop)
            } else {
                Value::Bool(false)
            };
            event.set("stop", stop).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_date(self)` (calendar_event.py:562): this onchange is
    /// required for cases where the stop/start is False and we set an allday
    /// event. The inverse method is not called in this case because
    /// start_date/stop_date are not used in any compute/related, so we need an
    /// onchange to set the start/stop values in the form view.
    pub async fn _onchange_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let stop_date = event.get("stop_date").await?;
            let start_date = event.get("start_date").await?;
            if stop_date.is_truthy() && start_date.is_truthy() {
                let start = Value::Datetime(value_at_hour(&start_date, 8)?);
                let stop = Value::Datetime(value_at_hour(&stop_date, 18)?);
                event
                    .with_context(vals! {"is_calendar_event_new": true})
                    .call("write", &[vals! {"start": start, "stop": stop}.into()], &Object::new())
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_dates(self)` (calendar_event.py:574): this method is used to
    /// set the start and stop values of all day events. The calendar view
    /// needs date_start and date_stop values to display correctly the allday
    /// events across several days. As the user edit the {start,stop}_date
    /// fields when allday is true, this inverse method is needed to update the
    /// start/stop value and have a relevant calendar view.
    pub async fn _inverse_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for meeting in recs.iter() {
            if !meeting.get("allday").await?.is_truthy() {
                continue;
            }
            // Convention break:
            // stop and start are NOT in UTC in allday event
            // in this case, they actually represent a date
            // because fullcalendar just drops times for full day events.
            // i.e. Christmas is on 25/12 for everyone
            // even if people don't celebrate it simultaneously
            // Python: `meeting.stop_date or meeting.stop`
            let stop_date = meeting.get("stop_date").await?;
            let stop_fallback = meeting.get("stop").await?;
            let enddate = value_at_hour(
                if stop_date.is_truthy() { &stop_date } else { &stop_fallback },
                18,
            )?;
            let start_date = meeting.get("start_date").await?;
            let start_fallback = meeting.get("start").await?;
            let startdate = value_at_hour(
                if start_date.is_truthy() { &start_date } else { &start_fallback },
                8, // Set 8 AM
            )?;
            if start_date.is_truthy() && stop_date.is_truthy() {
                // If start_date or stop_date is set, use start_date and stop_date;
                // otherwise, use start and stop.
                meeting
                    .call("write", &[vals! {"start": Value::Datetime(startdate), "stop": Value::Datetime(enddate)}.into()], &Object::new())
                    .await?;
            } else {
                meeting
                    .call(
                        "write",
                        &[vals! {"start_date": Value::Datetime(startdate), "stop_date": Value::Datetime(enddate)}.into()],
                        &Object::new(),
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_closing_date(self)` (calendar_event.py:609).
    pub async fn _check_closing_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for meeting in recs.iter() {
            let allday = meeting.get("allday").await?.is_truthy();
            let name = meeting.get("name").await?.to_string();
            if !allday {
                let start = meeting.get("start").await?;
                let stop = meeting.get("stop").await?;
                if start.is_truthy() && stop.is_truthy() {
                    let (Some(start_dt), Some(stop_dt)) = (start.as_datetime(), stop.as_datetime()) else {
                        return Err(OdooError::internal("event start/stop is not a datetime"));
                    };
                    if stop_dt < start_dt {
                        return Err(OdooError::validation(format!(
                            "The ending date and time cannot be earlier than the starting date and time.\n\
                             Meeting \u{201c}{name}\u{201d} starts at {} and ends at {}",
                            start.to_string(),
                            stop.to_string(),
                        )));
                    }
                }
            }
            if allday {
                let start_date = meeting.get("start_date").await?;
                let stop_date = meeting.get("stop_date").await?;
                if start_date.is_truthy() && stop_date.is_truthy() {
                    let (Some(start_dt), Some(stop_dt)) = (start_date.as_date(), stop_date.as_date()) else {
                        return Err(OdooError::internal("event start_date/stop_date is not a date"));
                    };
                    if stop_dt < start_dt {
                        return Err(OdooError::validation(format!(
                            "The ending date cannot be earlier than the starting date.\n\
                             Meeting \u{201c}{name}\u{201d} starts on {} and ends on {}",
                            start_date.to_string(),
                            stop_date.to_string(),
                        )));
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_organizer_validation_conditions(self, vals_list)`
    /// (calendar_event.py:632): method for check in the microsoft_calendar
    /// module that needs to be overridden in appointment.
    pub async fn _check_organizer_validation_conditions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from_vec(
            (0..vals_list.len()).map(|_| Value::Bool(true)),
        )))
    }
}

method! {
    /// `_compute_rrule_type_ui(self)` (calendar_event.py:639).
    pub async fn _compute_rrule_type_ui(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let defaults_value = ret_value(
            recs.env()
                .model("calendar.recurrence")
                .call("default_get", &[v!(["interval", "rrule_type"])], &Object::new())
                .await?,
            "calendar.recurrence.default_get",
        )?;
        let defaults = defaults_value.as_object().cloned().unwrap_or_default();
        for event in recs.iter() {
            if !event.get("recurrency").await?.is_truthy() {
                continue;
            }
            let recurrence = event.recs("recurrence_id").await?;
            let value = if !recurrence.is_empty() {
                let interval = recurrence.get("interval").await?;
                if interval.py_eq(&v!(1)) {
                    recurrence.get("rrule_type").await?
                } else {
                    v!("custom")
                }
            } else {
                defaults.get("rrule_type").cloned().unwrap_or(Value::Bool(false))
            };
            event.set("rrule_type_ui", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_recurrence(self)` (calendar_event.py:649).
    pub async fn _compute_recurrence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `recurrence_fields = self._get_recurrent_fields()`
        // (calendar_event.py:2148, unit calendar-mdl-calendar_event_3); the
        // set of field names crosses the dynamic call as an array of strings
        let recurrence_fields_value =
            ret_value(recs.call("_get_recurrent_fields", &[], &Object::new()).await?, "_get_recurrent_fields")?;
        let recurrence_fields: Vec<String> = recurrence_fields_value
            .as_slice()
            .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        // computes need to set a value
        let false_values: Object =
            recurrence_fields.iter().map(|field| (field.clone(), Value::Bool(false))).collect();
        let fields_value = Value::from_vec(recurrence_fields.iter().map(|field| v!(field.as_str())));
        // Python: `defaults = self.env['calendar.recurrence'].default_get(recurrence_fields)`
        let defaults_value = ret_value(
            recs.env().model("calendar.recurrence").call("default_get", &[fields_value.clone()], &Object::new()).await?,
            "calendar.recurrence.default_get",
        )?;
        let defaults = defaults_value.as_object().cloned().unwrap_or_default();
        // Python: `default_rrule_values = self.recurrence_id.default_get(recurrence_fields)`
        let default_rrule_value = ret_value(
            recs.recs("recurrence_id").await?.call("default_get", &[fields_value], &Object::new()).await?,
            "calendar.recurrence.default_get",
        )?;
        let default_rrule_values = default_rrule_value.as_object().cloned().unwrap_or_default();
        for event in recs.iter() {
            if !event.get("recurrency").await?.is_truthy() {
                update_values(&event, false_values.clone()).await?;
                continue;
            }
            // Python: `current_rrule = (event.rrule_type if event.rrule_type_ui == "custom" else event.rrule_type_ui)`
            let rrule_type_ui = event.get("rrule_type_ui").await?;
            let current_rrule = if rrule_type_ui.as_str() == Some("custom") {
                event.get("rrule_type").await?
            } else {
                rrule_type_ui
            };
            // default recurrence values are needed to correctly compute the recurrence params
            update_values(&event, defaults.clone()).await?;
            // Python: `event_values = event._get_recurrence_params()` (unit calendar-mdl-calendar_event_3)
            let event_values = ret_value(
                event.call("_get_recurrence_params", &[], &Object::new()).await?,
                "_get_recurrence_params",
            )?;
            let event_values = event_values.as_object().cloned().unwrap_or_default();
            // Python: `rrule_values = {field: event.recurrence_id[field] for field in recurrence_fields
            //                        if event.recurrence_id[field]}`
            let recurrence = event.recs("recurrence_id").await?;
            let mut rrule_values: Object = Object::new();
            if !recurrence.is_empty() {
                for field in &recurrence_fields {
                    let value = recurrence.get(field).await?;
                    if value.is_truthy() {
                        rrule_values.insert(field.clone(), value);
                    }
                }
            }
            // Python: `rrule_values = rrule_values or default_rrule_values`
            if rrule_values.is_empty() {
                rrule_values = default_rrule_values.clone();
            }
            let rrule_type = if current_rrule.is_truthy() {
                current_rrule
            } else if rrule_values.get("rrule_type").map(Value::is_truthy).unwrap_or(false) {
                rrule_values.get("rrule_type").cloned().unwrap_or(Value::Bool(false))
            } else {
                defaults.req("rrule_type")?.clone()
            };
            rrule_values.insert("rrule_type".to_string(), rrule_type);
            // Python: `event.update({**false_values, **defaults, **event_values, **rrule_values})`
            let mut merged = false_values.clone();
            for (key, value) in &defaults {
                merged.insert(key.clone(), value.clone());
            }
            for (key, value) in &event_values {
                merged.insert(key.clone(), value.clone());
            }
            for (key, value) in &rrule_values {
                merged.insert(key.clone(), value.clone());
            }
            update_values(&event, merged).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_description(self)` (calendar_event.py:671).
    pub async fn _compute_display_description(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let description = event.get("description").await?;
            let value = !odoo_tools::mail::is_html_empty(description.as_str());
            event.set("display_description", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_google_calendar_url(self)` (calendar_event.py:676).
    pub async fn _compute_google_calendar_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let (url_date_start, url_date_stop) = if !event.get("allday").await?.is_truthy() {
                let start = event.get("start").await?;
                let stop = event.get("stop").await?;
                let start_dt = start
                    .as_datetime()
                    .ok_or_else(|| OdooError::internal(format!("event start is not a datetime: {}", start.py_repr())))?;
                let stop_dt = stop
                    .as_datetime()
                    .ok_or_else(|| OdooError::internal(format!("event stop is not a datetime: {}", stop.py_repr())))?;
                (
                    start_dt.format("%Y%m%dT%H%M%SZ").to_string(),
                    stop_dt.format("%Y%m%dT%H%M%SZ").to_string(),
                )
            } else {
                let start_date = event.get("start_date").await?;
                let stop_date = event.get("stop_date").await?;
                let start_d = start_date
                    .as_date()
                    .ok_or_else(|| OdooError::internal(format!("event start_date is not a date: {}", start_date.py_repr())))?;
                let stop_d = stop_date
                    .as_date()
                    .ok_or_else(|| OdooError::internal(format!("event stop_date is not a date: {}", stop_date.py_repr())))?;
                (start_d.format("%Y%m%d").to_string(), stop_d.format("%Y%m%d").to_string())
            };
            let summary = ret_value(
                event.call("_get_customer_summary", &[], &Object::new()).await?,
                "_get_customer_summary",
            )?;
            let details = ret_value(
                event.call("_get_customer_description", &[], &Object::new()).await?,
                "_get_customer_description",
            )?;
            let mut params = vals! {
                "action": "TEMPLATE",
                "text": summary,
                "dates": format!("{url_date_start}/{url_date_stop}"),
                "details": details,
            };
            let location = event.get("location").await?;
            if location.is_truthy() {
                params.insert("location".into(), Value::from(location.to_string().replace(", ", " ")));
            }
            event
                .set(
                    "google_calendar_url",
                    format!("https://www.google.com/calendar/render?{}", url_encode(&params)),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_unavailable_partner_ids(self)` (calendar_event.py:695).
    pub async fn _compute_unavailable_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.set("unavailable_partner_ids", Value::Bool(false)).await?;
        for (start, stop, events) in intervals_from_events(recs).await? {
            // Python: `events.partner_ids._get_busy_calendar_events(start, stop)`
            // — a `{partner_id: calendar.event recordset}` dict, crossing the
            // dynamic call as an object keyed by the decimal id string with
            // the recordsets as ids
            let partners = events.recs("partner_ids").await?;
            let busy_value = ret_value(
                partners
                    .call("_get_busy_calendar_events", &[Value::Datetime(start), Value::Datetime(stop)], &Object::new())
                    .await?,
                "res.partner._get_busy_calendar_events",
            )?;
            let busy = busy_value.as_object().cloned().unwrap_or_default();
            for event in events.iter() {
                let mut unavailable_ids: Vec<i64> = Vec::new();
                for partner in event.recs("partner_ids").await?.iter() {
                    // Python: `events_by_partner_id.get(partner._origin.id, self.env["calendar.event"])`
                    let partner_events = match origin_db_id(&partner)
                        .map(|id| busy.get(&id.to_string()))
                        .flatten()
                    {
                        Some(value) => ret_records(Ret::Value(value.clone()), recs, "_get_busy_calendar_events")?,
                        None => recs.browse(()),
                    };
                    let unavailable = ret_value(
                        event
                            .call(
                                "_is_partner_unavailable",
                                &[partner.id()?.to_value(), rec_ids_value(&partner_events)?],
                                &Object::new(),
                            )
                            .await?,
                        "_is_partner_unavailable",
                    )?
                    .is_truthy();
                    if unavailable {
                        // Python: `event.unavailable_partner_ids |= partner`
                        if let Some(id) = partner.id().ok().and_then(|id| id.as_i64()) {
                            if !unavailable_ids.contains(&id) {
                                unavailable_ids.push(id);
                            }
                        }
                    }
                }
                if !unavailable_ids.is_empty() {
                    let current = event.get("unavailable_partner_ids").await?;
                    let mut ids = ids_of_value(&current);
                    for id in unavailable_ids {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                    event
                        .set("unavailable_partner_ids", Value::from_vec(ids.into_iter().map(Value::Int)))
                        .await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_videocall_location(self)` (calendar_event.py:706).
    pub async fn _compute_videocall_location(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            if event.get("videocall_source").await?.as_str() == Some("discuss") {
                event.call("_set_discuss_videocall_location", &[], &Object::new()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_calendar_event_ensure_token(self)` (calendar_event.py:711): get the
    /// calendar event access token. Creating one if there's none.
    pub async fn _calendar_event_ensure_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let token = recs.get("access_token").await?;
        if !token.is_truthy() {
            // we use a `write` to force the cache clearing otherwise `return
            // self.access_token` will return False
            let new_token = uuid::Uuid::new_v4().to_string();
            recs.sudo(true).call("write", &[vals! {"access_token": new_token}.into()], &Object::new()).await?;
            return Ok(Ret::Value(recs.get("access_token").await?));
        }
        Ok(Ret::Value(token))
    }
}

method! {
    /// `_is_partner_unavailable(self, partner, partner_events)`
    /// (calendar_event.py:719). ``partner_events`` crosses the dynamic call
    /// as the ids of the busy events.
    pub async fn _is_partner_unavailable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _partner: Value = p.get("partner", Value::Null)?;
        let partner_events: Value = p.get("partner_events", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let start = recs.get("start").await?;
        let stop = recs.get("stop").await?;
        let (Some(start_dt), Some(stop_dt)) = (start.as_datetime(), stop.as_datetime()) else {
            return Err(OdooError::internal("event start/stop is not a datetime"));
        };
        // Python: `any(intervals_overlap((self.start, self.stop), (pe.start, pe.stop))
        //            for pe in partner_events if pe != self)`
        for id in ids_of_value(&partner_events) {
            let partner_event = recs.browse(Id::Db(id));
            if partner_event == *recs {
                continue;
            }
            let pe_start = partner_event.get("start").await?;
            let pe_stop = partner_event.get("stop").await?;
            let (Some(pe_start_dt), Some(pe_stop_dt)) = (pe_start.as_datetime(), pe_stop.as_datetime()) else {
                return Err(OdooError::internal("busy event start/stop is not a datetime"));
            };
            if intervals_overlap((start_dt, stop_dt), (pe_start_dt, pe_stop_dt)) {
                return Ok(Ret::Value(v!(true)));
            }
        }
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_set_videocall_location(self, vals_list)` (calendar_event.py:727).
    ///
    /// Deviation: the Python method mutates the dicts of ``vals_list`` in
    /// place; a mutation cannot cross the dynamic `call`, so the port returns
    /// the (possibly updated) ``vals_list`` and the callers re-take it.
    pub async fn _set_videocall_location(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let base = ParsedUrl::parse(&ret_value(recs.call("get_base_url", &[], &Object::new()).await?, "get_base_url")?.to_string());
        let mut result = Vec::with_capacity(vals_list.len());
        for vals in &vals_list {
            let mut vals = vals.as_object().cloned().unwrap_or_default();
            let location = vals.get("videocall_location").cloned().unwrap_or(Value::Bool(false));
            if !location.is_truthy() {
                result.push(Value::Object(vals));
                continue;
            }
            let url = ParsedUrl::parse(&location.to_string());
            if url.scheme == "http" || url.scheme == "https" {
                result.push(Value::Object(vals));
                continue;
            }
            // relative url to convert to absolute
            vals.insert(
                "videocall_location".into(),
                Value::from(url.with_scheme_and_netloc(&base.scheme, &base.netloc).to_url()),
            );
            result.push(Value::Object(vals));
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `_compute_videocall_source(self)` (calendar_event.py:740).
    pub async fn _compute_videocall_source(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let location = event.get("videocall_location").await?;
            let value = if location.is_truthy() && location.to_string().contains(DISCUSS_ROUTE) {
                "discuss"
            } else {
                "custom"
            };
            event.set("videocall_source", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_discuss_videocall_location(self)` (calendar_event.py:747): this
    /// method sets the videocall_location to a discuss route. If no
    /// access_token exists for this event, we create one. Note that recurring
    /// events will have different access_tokens. This is done by design to
    /// prevent users not being able to join a discuss meeting because the
    /// base event of the recurrency was deleted.
    pub async fn _set_discuss_videocall_location(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let token = ret_value(
            recs.call("_calendar_event_ensure_token", &[], &Object::new()).await?,
            "_calendar_event_ensure_token",
        )?;
        let base_url = ret_value(recs.call("get_base_url", &[], &Object::new()).await?, "get_base_url")?;
        recs
            .set(
                "videocall_location",
                format!("{}/{}/{}", base_url.to_string(), DISCUSS_ROUTE, token.to_string()),
            )
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `get_discuss_videocall_location(self)` (calendar_event.py:757).
    pub async fn get_discuss_videocall_location(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `access_token = uuid.uuid4().hex` — the 32 hex digits of the
        // uuid without the dashes are `Uuid::simple()`
        let access_token = uuid::Uuid::new_v4().simple().to_string();
        let base_url = ret_value(recs.call("get_base_url", &[], &Object::new()).await?, "get_base_url")?;
        Ok(Ret::Value(Value::from(format!(
            "{}/{}/{}",
            base_url.to_string(),
            DISCUSS_ROUTE,
            access_token
        ))))
    }
}

method! {
    /// `_onchange_name_extract_time(self)` (calendar_event.py:762).
    pub async fn _onchange_name_extract_time(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let quick_create = recs.env().context().get("is_quick_create_form").map(Value::is_truthy).unwrap_or(false);
        for event in recs.iter() {
            let name = event.get("name").await?;
            let allday = event.get("allday").await?;
            // Python: `if not ... or not event.name or not event.allday: continue` —
            // only all-day events get their time extracted from the title
            if !quick_create || !name.is_truthy() || !allday.is_truthy() {
                continue;
            }
            let parsed_time = ret_value(
                event.call("_parse_time_from_title", &[], &Object::new()).await?,
                "_parse_time_from_title",
            )?;
            if !parsed_time.is_truthy() {
                continue;
            }
            let items = parsed_time
                .as_slice()
                .ok_or_else(|| OdooError::internal("_parse_time_from_title did not return a (start, stop) pair"))?
                .to_vec();
            let start = items.first().cloned().unwrap_or(Value::Bool(false));
            let stop = items.get(1).cloned().unwrap_or(Value::Bool(false));
            update_values(&event, vals! {"allday": false, "start": start, "stop": stop}).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_parse_time_from_title(self)` (calendar_event.py:777): extract
    /// datetime information from an event title. Returns a tuple of
    /// (start_datetime_utc, end_datetime_utc) or None if no time is found
    /// (`False` in the port's `Value` shape).
    pub async fn _parse_time_from_title(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let name = recs.get("name").await?;
        let Some(matched) = name.as_str().and_then(search_time_in_title) else {
            return Ok(Ret::Value(Value::Bool(false)));
        };
        let start_time = babel_parse_time(&matched.start_raw)?;
        let end_time = match &matched.end_raw {
            Some(raw) => Some(babel_parse_time(raw)?),
            None => None,
        };
        // The user enters the meeting time in their own timezone, but we store it as UTC
        // Python: `tz = ZoneInfo(self.env.context.get('tz') or self.env.user.tz or 'UTC')`
        let tz_name = context_or_user_tz_name(recs).await;
        let tz = odoo_tools::_monkeypatches::zoneinfo::resolve_timezone(&tz_name)
            .ok_or_else(|| OdooError::internal(format!("timezone {tz_name:?} not found")))?;
        let start = recs.get("start").await?;
        let start_dt = start
            .as_datetime()
            .ok_or_else(|| OdooError::internal(format!("event start is not a datetime: {}", start.py_repr())))?;
        let date = start_dt.date();
        // Combine event date and parsed time, using the user's timezone
        let start_local = date.and_time(start_time);
        let mut end_local = match end_time {
            Some(end_time) => date.and_time(end_time),
            None => start_local + Duration::hours(1),
        };
        // 9 to 5 should assume 9am to 5pm
        if start_local > end_local && start_time.hour() <= 12 {
            end_local += Duration::hours(12);
        }
        // Handle overnight events edge case (e.g. 23:00 - 01:00)
        if end_local <= start_local {
            end_local += Duration::days(1);
        }
        // `astimezone(UTC).replace(tzinfo=None)`; an ambiguous local time (DST
        // fall-back) takes the earlier offset, like Python's `fold=0`; a wall
        // time inside a DST gap takes the offset before the transition (one
        // hour earlier maps to a real instant)
        use chrono::TimeZone;
        let to_utc = |local: NaiveDateTime| -> NaiveDateTime {
            match tz.from_local_datetime(&local) {
                chrono::LocalResult::Single(aware) => aware.naive_utc(),
                chrono::LocalResult::Ambiguous(earliest, _) => earliest.naive_utc(),
                chrono::LocalResult::None => {
                    let shifted = tz.from_local_datetime(&(local - Duration::hours(1)));
                    match shifted {
                        chrono::LocalResult::Single(aware) => aware.naive_utc() + Duration::hours(1),
                        _ => local,
                    }
                }
            }
        };
        Ok(Ret::Value(v!([Value::Datetime(to_utc(start_local)), Value::Datetime(to_utc(end_local))])))
    }
}
