//! Port of `odoo/addons/calendar/models/calendar_alarm_manager.py` (unit
//! calendar-mdl-calendar_alarm): `CalendarAlarm_Manager`
//! (`calendar.alarm_manager`, an AbstractModel).
//!
//! The queries keep their Python SQL text: they are built with
//! `odoo_tools::sql::SQL` (SQL terms spliced as `SqlArg::Sql`, parameters as
//! `SqlArg::Value`) and executed through `cr.execute(sql_tuple)`.

use chrono::Duration;
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields_temporal::{datetime_from_string, datetime_now, datetime_to_string};
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_tools::sql::{SqlArg, SQL};

/// `class CalendarAlarm_Manager(models.AbstractModel)`
/// (calendar_alarm_manager.py:11).
pub struct CalendarAlarmManager;

impl ModelDef for CalendarAlarmManager {
    fn module(&self) -> &'static str {
        "calendar"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("calendar.alarm_manager") // _name
            .description("Event Alarm Manager") // _description
            .abstract_() // models.AbstractModel
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_next_potential_limit_alarm", _get_next_potential_limit_alarm),
            Method::new("do_check_alarm_for_one_date", do_check_alarm_for_one_date),
            // @api.model
            Method::new("_get_notify_alert_extra_conditions", _get_notify_alert_extra_conditions).model(),
            Method::new("_get_events_by_alarm_to_notify", _get_events_by_alarm_to_notify),
            // @api.model
            Method::new("_send_reminder", _send_reminder).model(),
            // @api.model
            Method::new("get_next_notif", get_next_notif).model(),
            Method::new("do_notif_reminder", do_notif_reminder),
            Method::new("_notify_next_alarm", _notify_next_alarm),
            Method::new("_format_notification_message", _format_notification_message),
        ]
    }
}

method! {
    /// `_get_next_potential_limit_alarm(self, alarm_type, seconds=None, partners=None)`
    /// (calendar_alarm_manager.py:15).
    pub async fn _get_next_potential_limit_alarm(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let alarm_type: String = p.get("alarm_type", String::new())?;
        let seconds: Option<f64> = p.opt("seconds")?;
        let partners_value: Value = p.get("partners", Value::Null)?;
        p.done()?;

        // flush models before making queries
        for model_name in ["calendar.alarm", "calendar.event", "calendar.recurrence"] {
            recs.model(model_name).flush_model(None).await?;
        }

        let partners = if partners_value.is_truthy() {
            Some(recs.model("res.partner").browse(
                super::db_ids_of_value(&partners_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
            ))
        } else {
            None
        };

        let delta_request = SQL::format(
            "
            SELECT
                rel.calendar_event_id,
                max(alarm.duration_minutes) AS max_delta,
                min(alarm.duration_minutes) AS min_delta
            FROM
                calendar_alarm_calendar_event_rel AS rel
            LEFT JOIN calendar_alarm AS alarm ON alarm.id = rel.calendar_alarm_id
            WHERE alarm.alarm_type = %s
            GROUP BY rel.calendar_event_id
        ",
            [SqlArg::Value(Value::from(alarm_type.clone()))],
        )?;
        let base_request = SQL::format(
            "
            SELECT
                cal.id,
                cal.start - interval '1' minute * calcul_delta.max_delta AS first_alarm,
                cal.stop - interval '1' minute * calcul_delta.min_delta AS last_alarm,
                cal.start AS first_meeting,
                cal.stop AS last_meeting,
                calcul_delta.min_delta,
                calcul_delta.max_delta
            FROM
                calendar_event AS cal
            INNER JOIN calcul_delta ON calcul_delta.calendar_event_id = cal.id
            %s
        ",
            [SqlArg::Sql(match &partners {
                Some(partners) => SQL::format(
                    "
            INNER JOIN calendar_event_res_partner_rel AS part_rel
                ON part_rel.calendar_event_id = cal.id
                AND part_rel.res_partner_id IN %s
            WHERE cal.active = True
        ",
                    [SqlArg::Value(Value::Tuple(partners.ids().iter().map(Id::to_value).collect()))],
                )?,
                None => SQL::new("WHERE cal.active = True")?,
            })],
        )?;

        // Upper bound on first_alarm of requested events
        let now = recs.env().cr().now().await?;
        let first_alarm_max_value = match seconds {
            None =>
                // first alarm in the future + 3 minutes if there is one, now otherwise
                SQL::format_named(
                    "
                COALESCE((SELECT MIN(cal.start - interval '1' minute  * calcul_delta.max_delta)
                FROM calendar_event cal
                RIGHT JOIN calcul_delta ON calcul_delta.calendar_event_id = cal.id
                WHERE cal.start - interval '1' minute  * calcul_delta.max_delta > %(now)s
            ) + interval '3' minute, %(now)s)",
                    &vals! {"now": Value::from(now)},
                )?,
            Some(seconds) =>
                // now + given seconds — the Python call mixes positional and
                // named arguments (which LiteralSQL refuses); the port keeps
                // the evident intent, splicing in appearance order
                SQL::format(
                    "(%s + interval %s second )",
                    [SqlArg::Value(Value::from(now)), SqlArg::Value(Value::from(seconds))],
                )?,
        };

        recs.env().flush_all().await?;
        let query = SQL::format(
            "
            WITH calcul_delta AS (%s)
            SELECT *
                FROM ( %s ) AS ALL_EVENTS
            WHERE ALL_EVENTS.first_alarm < %s
                AND ALL_EVENTS.last_alarm > (%s)
        ",
            [
                SqlArg::Sql(delta_request),
                SqlArg::Sql(base_request),
                SqlArg::Sql(first_alarm_max_value),
                SqlArg::Value(Value::from(recs.env().cr().now().await?)),
            ],
        )?;
        let (code, params) = query.sql_tuple();
        recs.env().cr().execute(code, &params).await?;
        let rows = recs.env().cr().fetchall().await?;

        // Python: `{event_id: {...}}` — a dict keyed by the event id; the port
        // keys it by the decimal id string
        let mut result = Object::new();
        for row in rows {
            let parts = row.as_slice();
            let Some(event_id) = parts.first().and_then(Value::as_i64) else { continue };
            result.insert(
                event_id.to_string(),
                vals! {
                    "event_id": event_id,
                    "first_alarm": parts.get(1).cloned().unwrap_or(Value::Null),
                    "last_alarm": parts.get(2).cloned().unwrap_or(Value::Null),
                    "first_meeting": parts.get(3).cloned().unwrap_or(Value::Null),
                    "last_meeting": parts.get(4).cloned().unwrap_or(Value::Null),
                    "min_duration": parts.get(5).cloned().unwrap_or(Value::Null),
                    "max_duration": parts.get(6).cloned().unwrap_or(Value::Null),
                }
                .into(),
            );
        }

        // determine accessible events
        let event_ids: Vec<odoo_orm::identifiers::Id> = result
            .keys()
            .filter_map(|key| key.parse::<i64>().ok())
            .map(odoo_orm::identifiers::Id::Db)
            .collect();
        let events = recs.model("calendar.event").browse(event_ids);
        let accessible = super::ret_records(
            events.call("_filtered_access", &[v!("read")], &Object::new()).await?,
            "calendar.event._filtered_access",
        )?;
        let accessible_ids: Vec<i64> = accessible.ids().iter().filter_map(Id::as_i64).collect();
        let filtered: Object = result
            .into_iter()
            .filter(|(key, _)| key.parse::<i64>().is_ok_and(|id| accessible_ids.contains(&id)))
            .collect();
        Ok(Ret::Value(Value::Object(filtered)))
    }
}

method! {
    /// `do_check_alarm_for_one_date(self, one_date, event, event_maxdelta,
    /// in_the_next_X_seconds, alarm_type, after=False, missing=False)`
    /// (calendar_alarm_manager.py:93): search for some alarms in the interval
    /// of time determined by some parameters (after, in_the_next_X_seconds, ...)
    ///
    /// :param one_date: date of the event to check (not the same that in the event browse if recurrent)
    /// :param event: Event browse record
    /// :param event_maxdelta: biggest duration from alarms for this event
    /// :param in_the_next_X_seconds: looking in the future (in seconds)
    /// :param after: if not False: will return alert if after this date (date as string - todo: change in master)
    /// :param missing: if not False: will return alert even if we are too late
    /// :param notif: Looking for type notification
    /// :param mail: looking for type email
    pub async fn do_check_alarm_for_one_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let one_date: Option<chrono::NaiveDateTime> = p.opt("one_date")?;
        let Some(one_date) = one_date else {
            return Err(OdooError::internal(
                "do_check_alarm_for_one_date() missing 1 required positional argument: 'one_date'",
            ));
        };
        let event_value: Value = p.get("event", Value::Null)?;
        let event_maxdelta: f64 = p.get("event_maxdelta", 0.0)?;
        let in_the_next_x_seconds: f64 = p.get("in_the_next_X_seconds", 0.0)?;
        let alarm_type: String = p.get("alarm_type", String::new())?;
        let after: Value = p.get("after", Value::Bool(false))?;
        let missing: Value = p.get("missing", Value::Bool(false))?;
        p.done()?;
        let event = recs.model("calendar.event").browse(
            super::db_ids_of_value(&event_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );

        let mut result: Vec<Value> = Vec::new();
        // TODO: remove event_maxdelta and if using it
        // Python: `one_date - timedelta(minutes=(missing * event_maxdelta))`
        let missing_minutes = if missing.is_truthy() { event_maxdelta } else { 0.0 };
        let past = one_date - Duration::minutes(missing_minutes as i64);
        let future = datetime_now() + Duration::seconds(in_the_next_x_seconds as i64);
        if future <= past {
            return Ok(Ret::Value(Value::from_vec(result)));
        }
        let alarms = event.recs("alarm_ids").await?;
        for alarm in alarms.iter() {
            if alarm.get("alarm_type").await?.as_str() != Some(alarm_type.as_str()) {
                continue;
            }
            let duration_minutes = alarm.get("duration_minutes").await?.to_f64().unwrap_or_default();
            // Python: `past = one_date - timedelta(minutes=(missing * alarm.duration_minutes))`
            let past = one_date - Duration::minutes((missing_minutes * duration_minutes) as i64);
            if future <= past {
                continue;
            }
            if after.is_truthy() {
                // Python: `past <= fields.Datetime.from_string(after)`
                let Some(after_date) = datetime_from_string(&after)? else {
                    return Err(OdooError::internal(format!(
                        "unsupported operand type(s) for <=: 'datetime.datetime' and 'NoneType' (from_string({}))",
                        after.py_repr()
                    )));
                };
                if past <= after_date {
                    continue;
                }
            }
            let alarm_id = super::db_id(&alarm.id()?)?;
            let event_id = event.id()?.to_value();
            result.push(
                vals! {
                    "alarm_id": alarm_id,
                    "event_id": event_id,
                    "notify_at": Value::from(one_date - Duration::minutes(duration_minutes as i64)),
                }
                .into(),
            );
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `_get_notify_alert_extra_conditions(self, alarm_type=None)`
    /// (calendar_alarm_manager.py:126), `@api.model`: to be overriden on
    /// inherited modules adding extra conditions to extract only the unsynced
    /// events. The Python returns an empty `SQL("")`; the port returns the
    /// rendered SQL text (a dynamic call cannot carry an `SQL` object).
    pub async fn _get_notify_alert_extra_conditions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _alarm_type: Option<Value> = p.opt("alarm_type")?;
        p.done()?;
        let _ = recs;
        let sql = SQL::new("")?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }
}

method! {
    /// `_get_events_by_alarm_to_notify(self, alarm_type)`
    /// (calendar_alarm_manager.py:133): get the events with an alarm of the
    /// given type between the cron last call and now.
    ///
    /// Please note that all new reminders created since the cron last
    /// call with an alarm prior to the cron last call are skipped by
    /// design. The attendees receive an invitation for any new event
    /// already.
    pub async fn _get_events_by_alarm_to_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let alarm_type: String = p.get("alarm_type", String::new())?;
        p.done()?;
        // Python: `self.env.context.get('lastcall', False) or fields.Date.today() - timedelta(weeks=1)`
        let lastcall = match recs.env().context().get("lastcall").filter(|value| value.is_truthy()) {
            Some(lastcall) => lastcall.clone(),
            None => Value::from(odoo_orm::fields_temporal::date_today() - Duration::weeks(1)),
        };
        let extra_conditions = super::ret_value(
            recs.call("_get_notify_alert_extra_conditions", &[Value::from(alarm_type.clone())], &Object::new()).await?,
            "_get_notify_alert_extra_conditions",
        )?
        .to_string();
        let now = datetime_now();
        let query = SQL::format(
            "
            SELECT alarm.id, event.id
              FROM calendar_event AS event
              JOIN calendar_alarm_calendar_event_rel AS event_alarm_rel
                ON event.id = event_alarm_rel.calendar_event_id
              JOIN calendar_alarm AS alarm
                ON event_alarm_rel.calendar_alarm_id = alarm.id
             WHERE alarm.alarm_type = %s
               AND event.active
               AND event.is_draft IS NOT TRUE
               AND event.start - CAST(alarm.duration || ' ' || alarm.interval AS Interval) >= %s
               AND event.start - CAST(alarm.duration || ' ' || alarm.interval AS Interval) < %s
               %s
        ",
            [
                SqlArg::Value(Value::from(alarm_type)),
                SqlArg::Value(lastcall),
                SqlArg::Value(Value::from(now)),
                SqlArg::Sql(SQL::new(extra_conditions)?),
            ],
        )?;
        let (code, params) = query.sql_tuple();
        recs.env().cr().execute(code, &params).await?;
        let rows = recs.env().cr().fetchall().await?;

        // Python: `{alarm_id: [event_ids]}` — a dict keyed by the alarm id;
        // the port keys it by the decimal id string
        let mut events_by_alarm: Object = Object::new();
        for row in rows {
            let parts = row.as_slice();
            let (Some(alarm_id), Some(event_id)) = (parts.first().and_then(Value::as_i64), parts.get(1).and_then(Value::as_i64))
            else {
                continue;
            };
            let entry = events_by_alarm.entry(alarm_id.to_string()).or_insert_with(|| Value::from_vec(Vec::<Value>::new()));
            if let Some(items) = entry.as_array_mut() {
                items.push(Value::Int(event_id));
            }
        }
        Ok(Ret::Value(Value::Object(events_by_alarm)))
    }
}

method! {
    /// `_send_reminder(self)` (calendar_alarm_manager.py:172), `@api.model`:
    /// executed via cron.
    pub async fn _send_reminder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let events_by_alarm_value = super::ret_value(
            recs.call("_get_events_by_alarm_to_notify", &[v!("email")], &Object::new()).await?,
            "_get_events_by_alarm_to_notify",
        )?;
        let events_by_alarm = events_by_alarm_value.as_object().cloned().unwrap_or_default();
        if events_by_alarm.is_empty() {
            return Ok(Ret::None);
        }

        // force_send limit should apply to the total nb of attendees, not per alarm
        let force_send_limit = super::ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_int", &[v!("mail.mail_force_send_limit"), v!(100)], &Object::new())
                .await?,
            "ir.config_parameter.get_int",
        )?
        .to_i64()
        .unwrap_or(100);

        // Python: `list(set(event_id for event_ids in events_by_alarm.values()
        // for event_id in event_ids))` — the port keeps the first-seen order
        let mut event_ids: Vec<i64> = Vec::new();
        for event_ids_of_alarm in events_by_alarm.values() {
            for event_id in super::db_ids_of_value(event_ids_of_alarm) {
                if !event_ids.contains(&event_id) {
                    event_ids.push(event_id);
                }
            }
        }
        let events = recs
            .model("calendar.event")
            .browse(event_ids.into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>());
        let now = datetime_now();
        // Python: `events.filtered(lambda e: e.stop > now).attendee_ids
        //          .filtered(lambda a: a.state != 'declined')`
        let upcoming = events
            .filtered(|event| {
                Box::pin(async move {
                    let stop = event.get("stop").await?;
                    let Some(stop) = stop.as_datetime() else {
                        // Python: `False > datetime` raises TypeError
                        return Err(OdooError::internal(
                            "'>' not supported between instances of 'bool' and 'datetime.datetime'",
                        ));
                    };
                    Ok(stop > now)
                })
            })
            .await?
            .recs("attendee_ids")
            .await?;
        let attendees = upcoming
            .filtered(|attendee| {
                Box::pin(async move { Ok(attendee.get("state").await?.as_str() != Some("declined")) })
            })
            .await?;
        let alarm_ids: Vec<odoo_orm::identifiers::Id> = events_by_alarm
            .keys()
            .filter_map(|key| key.parse::<i64>().ok())
            .map(odoo_orm::identifiers::Id::Db)
            .collect();
        let alarms = recs.model("calendar.alarm").browse(alarm_ids);
        for alarm in alarms.iter() {
            let alarm_id = super::db_id(&alarm.id()?)?;
            let Some(events_of_alarm) = events_by_alarm.get(&alarm_id.to_string()) else { continue };
            let alarm_attendees = attendees
                .filtered(|attendee| {
                    let events_of_alarm = events_of_alarm.clone();
                    Box::pin(async move {
                        let event_id = attendee.recs("event_id").await?.get("id").await?.as_i64();
                        Ok(event_id.is_some_and(|event_id| {
                            super::db_ids_of_value(&events_of_alarm).contains(&event_id)
                        }))
                    })
                })
                .await?;
            // Python: `completion_log_message=_('The %s reminder was sent',
            //             Markup('<i>%s</i>') % alarm.name)` — the port keeps
            // the rendered string
            let alarm_name = alarm.get("name").await?.to_string();
            let completion_log_message = format!("The <i>{alarm_name}</i> reminder was sent");
            let mut notify_kwargs = vals! {
                "force_send": (attendees.len() as i64) <= force_send_limit,
                "notify_author": true,
                "completion_log_message": completion_log_message,
            };
            notify_kwargs.insert("mail_template".to_string(), alarm.get("mail_template_id").await?);
            alarm_attendees
                .with_context(vals! {"calendar_template_ignore_recurrence": true})
                .call("_notify_attendees", &[], &notify_kwargs)
                .await?;
        }

        events
            .call("_setup_event_recurrent_alarms", &[Value::Object(events_by_alarm)], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `get_next_notif(self)` (calendar_alarm_manager.py:198), `@api.model`.
    pub async fn get_next_notif(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let partner = recs.env().user().recs("partner_id").await?;
        let mut all_notif = Vec::new();

        if partner.is_empty() {
            return Ok(Ret::Value(v!([])));
        }

        let partners_value = super::rec_ids_value(&partner)?;
        let all_meetings = super::ret_object(
            recs
                .call(
                    "_get_next_potential_limit_alarm",
                    &[v!("notification"), Value::Null, partners_value],
                    &Object::new(),
                )
                .await?,
            "_get_next_potential_limit_alarm",
        )?;
        let time_limit = 3600.0 * 24.0; // return alarms of the next 24 hours
        let calendar_last_notif_ack = partner.get("calendar_last_notif_ack").await?;
        for (event_key, meeting_data) in &all_meetings {
            let Ok(event_id) = event_key.parse::<i64>() else { continue };
            let max_delta = meeting_data.get("max_duration").cloned().unwrap_or(Value::Null);
            let meeting = recs.model("calendar.event").browse(vec![odoo_orm::identifiers::Id::Db(event_id)]);
            // Python: `fields.Datetime.from_string(meeting.start)`
            let start = meeting.get("start").await?;
            let Some(in_date_format) = datetime_from_string(&start)? else {
                return Err(OdooError::internal(format!("from_string({}) gave None", start.py_repr())));
            };
            let last_found = super::ret_value(
                recs
                    .call(
                        "do_check_alarm_for_one_date",
                        &[
                            Value::from(in_date_format),
                            v!(event_id),
                            max_delta,
                            v!(time_limit),
                            v!("notification"),
                        ],
                        &vals! {"after": calendar_last_notif_ack.clone()},
                    )
                    .await?,
                "do_check_alarm_for_one_date",
            )?;
            for alert in last_found.as_slice().unwrap_or_default() {
                let reminder = super::ret_value(
                    recs.call("do_notif_reminder", &[alert.clone()], &Object::new()).await?,
                    "do_notif_reminder",
                )?;
                all_notif.push(reminder);
            }
        }
        Ok(Ret::Value(Value::from_vec(all_notif)))
    }
}

method! {
    /// `do_notif_reminder(self, alert)` (calendar_alarm_manager.py:217): the
    /// notification reminder of an alert, `None` for a non-notification alarm.
    pub async fn do_notif_reminder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let alert: Object = p.get("alert", Object::new())?;
        p.done()?;
        let alarm = recs.model("calendar.alarm").browse(
            super::db_ids_of_value(alert.get("alarm_id").unwrap_or(&Value::Null))
                .into_iter()
                .map(odoo_orm::identifiers::Id::Db)
                .collect::<Vec<_>>(),
        );
        let meeting = recs.model("calendar.event").browse(
            super::db_ids_of_value(alert.get("event_id").unwrap_or(&Value::Null))
                .into_iter()
                .map(odoo_orm::identifiers::Id::Db)
                .collect::<Vec<_>>(),
        );

        if alarm.get("alarm_type").await?.as_str() == Some("notification") {
            // Python: `delta = alert['notify_at'] - fields.Datetime.now()`
            //         `delta = delta.seconds + delta.days * 3600 * 24`
            let notify_at = alert.get("notify_at").cloned().unwrap_or(Value::Null);
            let Some(notify_at) = datetime_from_string(&notify_at)? else {
                return Err(OdooError::internal("do_notif_reminder: notify_at is not a datetime"));
            };
            let delta = notify_at - datetime_now();
            let delta = delta.num_seconds().rem_euclid(60 * 60 * 24) + delta.num_days() * 3600 * 24;

            let alarm_id = super::db_id(&alarm.id()?)?;
            let meeting_id = super::db_id(&meeting.id()?)?;
            let meeting_name = meeting.get("name").await?;
            let message = super::ret_value(
                recs
                    .call("_format_notification_message", &[v!(meeting_id), alarm.id()?.to_value()], &Object::new())
                    .await?,
                "_format_notification_message",
            )?;
            return Ok(Ret::Value(vals! {
                "alarm_id": alarm_id,
                "event_id": meeting_id,
                "title": meeting_name,
                "message": message,
                "timer": delta,
                "notify_at": datetime_to_string(&Value::from(notify_at))?,
            }.into()));
        }
        // a non-notification alarm falls through with no return value
        Ok(Ret::None)
    }
}

method! {
    /// `_notify_next_alarm(self, partner_ids)` (calendar_alarm_manager.py:234):
    /// sends through the bus the next alarm of given partners.
    pub async fn _notify_next_alarm(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Value = p.get("partner_ids", Value::Null)?;
        p.done()?;
        // Python: `('partner_id', 'in', tuple(partner_ids))`
        let users = recs
            .model("res.users")
            .search(
                &v!([
                    v!(["partner_id", "in", Value::Tuple(super::db_ids_of_value(&partner_ids).into_iter().map(Value::Int).collect())]),
                    v!(["share", "=", false]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        for user in users.iter() {
            let user_id = super::db_id(&user.id()?)?;
            let company_ids = user.sudo(true).recs("company_ids").await?;
            let notif = super::ret_value(
                recs
                    .with_user(user_id)
                    .with_context(vals! {"allowed_company_ids": super::rec_ids_value(&company_ids)?})
                    .call("get_next_notif", &[], &Object::new())
                    .await?,
                "get_next_notif",
            )?;
            user.call("_bus_send", &[v!("calendar.alarm"), notif], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_format_notification_message(self, event, alarm)`
    /// (calendar_alarm_manager.py:244).
    pub async fn _format_notification_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let event_value: Value = p.get("event", Value::Null)?;
        let alarm_value: Value = p.get("alarm", Value::Null)?;
        p.done()?;
        let event = recs.model("calendar.event").browse(
            super::db_ids_of_value(&event_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        let alarm = recs.model("calendar.alarm").browse(
            super::db_ids_of_value(&alarm_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        // Python: `fields.Datetime.context_timestamp(event, event.start).date()
        //          == fields.Date.context_today(event)`
        let start = event.get("start").await?;
        let Some(start_dt) = datetime_from_string(&start)? else {
            return Err(OdooError::internal(format!(
                "_format_notification_message: start is not a datetime ({})",
                start.py_repr()
            )));
        };
        let is_event_today = odoo_orm::fields_temporal::datetime_context_timestamp(&event, start_dt)
            .await?
            .date_naive()
            == odoo_orm::fields_temporal::date_context_today(&event, None).await?;
        // Python: `self.env['calendar.event'].get_formatted_date_and_time(
        //             event.start, "d MMMM", "short")` — the `(date, time)` pair
        let formatted = |event: &Records, timestamp: Value| {
            let event = event.clone();
            async move {
                super::ret_value(
                    event
                        .model("calendar.event")
                        .call(
                            "get_formatted_date_and_time",
                            &[timestamp, v!("d MMMM"), v!("short")],
                            &Object::new(),
                        )
                        .await?,
                    "calendar.event.get_formatted_date_and_time",
                )
            }
        };
        let split_pair = |pair: Value, what: &str| -> OdooResult<(String, String)> {
            let parts = pair.as_slice().ok_or_else(|| {
                OdooError::internal(format!("{what} did not return a (date, time) pair"))
            })?;
            Ok((parts.first().cloned().unwrap_or(Value::Null).to_string(), parts.get(1).cloned().unwrap_or(Value::Null).to_string()))
        };
        let (date_start, time_start) = split_pair(formatted(&event, start.clone()).await?, "get_formatted_date_and_time")?;
        let stop = event.get("stop").await?;
        let (date_stop, time_stop) = split_pair(formatted(&event, stop).await?, "get_formatted_date_and_time")?;

        let schedule = if is_event_today {
            if date_start == date_stop {
                // Python: _("%(time_start)s - %(time_stop)s", ...)
                format!("{time_start} - {time_stop}")
            } else {
                // Python: _("%(time_start)s - %(date_stop)s, %(time_stop)s", ...)
                format!("{time_start} - {date_stop}, {time_stop}")
            }
        } else {
            // Python: `event.duration < 24` (the duration field, in hours)
            let duration = event.get("duration").await?.to_f64().unwrap_or_default();
            if duration < 24.0 {
                // Python: _("%(date_start)s, %(time_start)s - %(time_stop)s", ...)
                format!("{date_start}, {time_start} - {time_stop}")
            } else {
                // Python: _("%(date_start)s, %(time_start)s - %(date_stop)s, %(time_stop)s", ...)
                format!("{date_start}, {time_start} - {date_stop}, {time_stop}")
            }
        };

        // Python: `event.location if event.location else _("Online")`
        let location = event.get("location").await?;
        let location = if location.is_truthy() { location.to_string() } else { "Online".to_string() };
        let body = alarm.get("body").await?;
        let body = if body.is_truthy() { body.to_string() } else { String::new() };

        // Python: `Markup("<br/>%(schedule)s<br/>%(location)s<br/>%(body)s") % {...}`
        // — a pre-rendered HTML fragment, kept as the plain string
        Ok(Ret::Value(Value::from(format!(
            "<br/>{schedule}<br/>{location}<br/>{body}"
        ))))
    }
}
