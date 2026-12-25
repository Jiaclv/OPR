//! The compute / search / inverse / onchange methods of `calendar.event`
//! (`calendar_event.py:338-541`, unit calendar-mdl-calendar_event_2): the
//! attendee and privacy computes, the calendar (owner) computes, the
//! start/stop/date trio and the linked-document reference pair.
//!
//! Cross-model calls go through the dynamic `recs.call` convention
//! (recordsets cross as ids); `calendar.recurrence`, `calendar.attendee` and
//! the mail models belong to other units.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::fields_reference::reference_parse;
use odoo_orm::fields_selection::selection_description_selection;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{domain_value, opt_id_of_value, rec_ids_value, ret_value, update_values};

method! {
    /// `_onchange_allday(self)` (calendar_event.py:339): an all-day meeting is
    /// shown as free.
    pub async fn _onchange_allday(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `for event in self.filtered(lambda event: event.allday)`
        for event in recs.iter() {
            if event.get("allday").await?.is_truthy() {
                event.set("show_as", "free").await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_calendar_id(self)` (calendar_event.py:344): the event is
    /// stored on the organizer's calendar.
    pub async fn _compute_calendar_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let user_id = event.get("user_id").await?;
            // Python: `event.calendar_id.owner_id` (False for no calendar)
            let calendar = event.recs("calendar_id").await?;
            let owner_id = if calendar.is_empty() {
                Value::Bool(false)
            } else {
                calendar.get("owner_id").await?
            };
            if user_id.py_eq(&owner_id) {
                continue;
            }
            let calendar_id = if user_id.is_truthy() {
                let users = event.recs("user_id").await?;
                ret_value(
                    users.call("_find_or_create_primary_calendar", &[], &Object::new()).await?,
                    "res.users._find_or_create_primary_calendar",
                )?
            } else {
                Value::Bool(false)
            };
            event.set("calendar_id", calendar_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_calendar_id_domain(self)` (calendar_event.py:349): the calendars
    /// the current user may write on.
    pub async fn _get_calendar_id_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let uid = recs.env().uid();
        Ok(Ret::Value(v!([
            v!(["calendar_user_ids", "any", v!([
                v!(["user_id", "=", uid]),
                v!(["access_role", "in", v!(["writer", "owner"])]),
            ])]),
        ])))
    }
}

method! {
    /// `_compute_calendar_is_displayed(self)` (calendar_event.py:357): with a
    /// single calendar there is no need to show the field on the form.
    pub async fn _compute_calendar_is_displayed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env_user = recs.env().user();
        let writable_calendars = env_user.recs("writable_calendar_ids").await?;
        for event in recs.iter() {
            let user_id = event.get("user_id").await?;
            let env_user_id = env_user.get("id").await?;
            let is_other_user = !user_id.py_eq(&env_user_id);
            let value = is_other_user || writable_calendars.len() > 1;
            event.set("calendar_is_displayed", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_should_show_status(self)` (calendar_event.py:363).
    pub async fn _compute_should_show_status(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env_user_partner = recs.env().user().recs("partner_id").await?;
        for event in recs.iter() {
            let current_attendee = event.recs("current_attendee").await?;
            let mut other_attendees = false;
            for attendee in event.recs("attendee_ids").await?.iter() {
                let partner = attendee.recs("partner_id").await?;
                if partner != env_user_partner {
                    other_attendees = true;
                    break;
                }
            }
            let value = !current_attendee.is_empty() && other_attendees;
            event.set("should_show_status", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_current_attendee(self)` (calendar_event.py:368): the
    /// attendee record of the current user, when invited.
    pub async fn _compute_current_attendee(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env_user_partner = recs.env().user().recs("partner_id").await?;
        for event in recs.iter() {
            let mut current: Option<Records> = None;
            for attendee in event.recs("attendee_ids").await?.iter() {
                let partner = attendee.recs("partner_id").await?;
                if partner == env_user_partner {
                    current = Some(attendee);
                    break;
                }
            }
            // Python: `current_attendee and current_attendee[0]`
            let value = match current {
                Some(attendee) => attendee.id()?.to_value(),
                None => Value::Bool(false),
            };
            event.set("current_attendee", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_current_attendee(self, operator, value)` (calendar_event.py:373).
    pub async fn _search_current_attendee(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let partner = recs.env().user().recs("partner_id").await?;
        let partner_id = partner.id()?;
        Ok(Ret::Value(v!([
            v!(["attendee_ids", "any", v!([
                v!(["partner_id", "=", partner_id.to_value()]),
                v!(["id", operator, value]),
            ])]),
        ])))
    }
}

method! {
    /// `_compute_alarm_ids(self)` (calendar_event.py:382): set a default alarm
    /// on the event if it's not all day. No default alarm if all day.
    pub async fn _compute_alarm_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let default_alarm = recs.env().ref_("calendar.alarm_notif_1", false).await?;
        for event in recs.iter() {
            let alarm_ids = event.recs("alarm_ids").await?;
            // Python: `if event.alarm_ids and event.alarm_ids._origin != default_alarm_id: continue`
            if !alarm_ids.is_empty() {
                let same_as_default = match &default_alarm {
                    Some(default_alarm) => alarm_ids.origin() == *default_alarm,
                    None => false,
                };
                if !same_as_default {
                    continue;
                }
            }
            let allday = event.get("allday").await?.is_truthy();
            let value = match (&default_alarm, allday) {
                (Some(alarm), false) => {
                    let mut ids = Vec::with_capacity(alarm.len());
                    for id in alarm.ids() {
                        ids.push(id.to_value());
                    }
                    Value::Array(ids)
                }
                _ => Value::Bool(false),
            };
            event.set("alarm_ids", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_attendees_count(self)` (calendar_event.py:391): per-state
    /// attendee counts.
    pub async fn _compute_attendees_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let mut count_event: HashMap<String, i64> = HashMap::new();
            for attendee in event.recs("attendee_ids").await?.iter() {
                let state = attendee.get("state").await?;
                // Python keys the dict by the selection value (`False` becomes
                // `'False'` in `str()` shapes, like `Value::to_string`)
                *count_event.entry(state.to_string()).or_insert(0) += 1;
            }
            let accepted_count = count_event.get("accepted").copied().unwrap_or(0);
            let declined_count = count_event.get("declined").copied().unwrap_or(0);
            let tentative_count = count_event.get("tentative").copied().unwrap_or(0);
            let attendees_count = event.recs("partner_ids").await?.len() as i64;
            update_values(&event, vals! {
                "accepted_count": accepted_count,
                "declined_count": declined_count,
                "tentative_count": tentative_count,
                "attendees_count": attendees_count,
                "awaiting_count": attendees_count - accepted_count - declined_count - tentative_count,
            }).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_user_can_edit(self)` (calendar_event.py:411).
    pub async fn _compute_user_can_edit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env_user = recs.env().user();
        let env_user_id = env_user.get("id").await?;
        let env_user_db_id = opt_id_of_value(&env_user_id);
        let writable_calendars = env_user.recs("writable_calendar_ids").await?;
        let is_system = ret_value(
            env_user.call("has_group", &[v!("base.group_system")], &Object::new()).await?,
            "res.users.has_group",
        )
        ?
        .is_truthy();
        // the insertion-ordered stand-in for Python's `set(editor_candidates)`
        let push_user = |ids: &mut Vec<i64>, value: &Value| {
            if let Some(id) = opt_id_of_value(value) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        };
        for event in recs.iter() {
            let calendar = event.recs("calendar_id").await?;
            let privacy = event.get("privacy").await?;
            let not_private = privacy.as_str() != Some("private");
            let calendar_truthy = !calendar.is_empty();
            // Python: `event.calendar_id and event.calendar_id.owner_id == self.env.user`
            let owner_is_user = calendar_truthy && calendar.recs("owner_id").await? == env_user;
            // Python: `event.calendar_id.id in self.env.user.writable_calendar_ids.ids`
            let calendar_db_id = if calendar_truthy { calendar.id().ok().and_then(|id| id.as_i64()) } else { None };
            let in_writable = calendar_db_id
                .map(|cid| writable_calendars.ids().iter().any(|wid| wid.as_i64() == Some(cid)))
                .unwrap_or(false);
            if (owner_is_user) || (in_writable && not_private) {
                event.set("user_can_edit", true).await?;
                continue;
            }
            // By default, only current attendees, the organizer and the creator can edit the event.
            let mut editor_candidates: Vec<i64> = Vec::new();
            for user in event.recs("partner_ids").await?.recs("user_ids").await?.iter() {
                push_user(&mut editor_candidates, &user.get("id").await?);
            }
            push_user(&mut editor_candidates, &event.get("user_id").await?);
            // Python: `(event.create_uid or self.env.user)`
            let create_uid = event.recs("create_uid").await?;
            if create_uid.is_empty() {
                push_user(&mut editor_candidates, &env_user_id);
            } else {
                push_user(&mut editor_candidates, &create_uid.get("id").await?);
            }
            // Right before saving the event, old partners must be able to save changes.
            let origin = event.origin();
            if !origin.is_empty() {
                for user in origin.recs("partner_ids").await?.recs("user_ids").await?.iter() {
                    push_user(&mut editor_candidates, &user.get("id").await?);
                }
            }
            // Non-private events must be editable by uninvited administrators.
            if is_system && not_private {
                push_user(&mut editor_candidates, &env_user_id);
            }
            let can_edit = env_user_db_id.map(|id| editor_candidates.contains(&id)).unwrap_or(false);
            event.set("user_can_edit", can_edit).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invalid_email_partner_ids(self)` (calendar_event.py:428).
    pub async fn _compute_invalid_email_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let partners = event.recs("partner_ids").await?;
            let invalid = partners
                .filtered(|partner| {
                    Box::pin(async move {
                        let email = partner.get("email").await?;
                        // Python: `not (a.email and single_email_re.match(a.email))`
                        let single_email = match email.as_str() {
                            Some(email) => !email.is_empty() && odoo_tools::mail::single_email_re_is_match(email),
                            None => false,
                        };
                        Ok(!single_email)
                    })
                })
                .await?;
            event.set("invalid_email_partner_ids", rec_ids_value(&invalid)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_effective_privacy(self)` (calendar_event.py:435).
    pub async fn _compute_effective_privacy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let privacy = event.get("privacy").await?;
            let effective = if privacy.is_truthy() {
                privacy
            } else {
                // Python: `event.sudo().calendar_id.calendar_default_privacy`
                let calendar = event.sudo(true).recs("calendar_id").await?;
                let mut effective = if calendar.is_empty() {
                    Value::Bool(false)
                } else {
                    calendar.get("calendar_default_privacy").await?
                };
                if !effective.is_truthy() {
                    let user_id = event.get("user_id").await?;
                    if user_id.is_truthy() {
                        let users = event.recs("user_id").await?;
                        let calendar = super::shared::ret_records(
                            users.call("_find_or_create_primary_calendar", &[], &Object::new()).await?,
                            &users,
                            "res.users._find_or_create_primary_calendar",
                        )?;
                        effective = calendar.get("calendar_default_privacy").await?;
                    } else {
                        effective = v!("public");
                    }
                }
                effective
            };
            event.set("effective_privacy", effective).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_effective_privacy(self, operator, value)` (calendar_event.py:441).
    pub async fn _search_effective_privacy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" && operator != "not in" {
            // Python returns `NotImplemented`, which fails in the caller; the
            // port raises the internal error that failure becomes
            return Err(OdooError::internal(format!(
                "_search_effective_privacy only supports 'in' and 'not in', got {operator:?}"
            )));
        }
        let false_value = || CondValue::Value(Value::Bool(false));
        let op_value = || CondValue::Value(value.clone());
        let privacy_field_domain = Domain::condition("privacy", operator.clone(), op_value());
        // If no privacy is set on the event, fallback to the calendar default privacy.
        let calendar_default_privacy_domain = Domain::and_all([
            Domain::condition("privacy", "=", false_value()),
            Domain::condition("calendar_id.calendar_default_privacy", operator.clone(), op_value()),
        ]);
        // If no privacy is set on the event nor on the calendar, fallback to the user default privacy.
        let user_primary_calendar_default_privacy_domain = Domain::and_all([
            Domain::condition("privacy", "=", false_value()),
            Domain::condition("calendar_id.calendar_default_privacy", "=", false_value()),
            Domain::condition("user_id.primary_calendar_id.calendar_default_privacy", operator.clone(), op_value()),
        ]);
        // If no privacy is set on the event nor on the calendar or the user, fallback to the public privacy.
        let public_domain_fallback = Domain::and_all([
            Domain::condition("user_id", "=", false_value()),
            Domain::condition("privacy", "=", false_value()),
            Domain::condition("calendar_id.calendar_default_privacy", "=", false_value()),
        ]);
        let domain = Domain::or_all([
            privacy_field_domain,
            calendar_default_privacy_domain,
            user_primary_calendar_default_privacy_domain,
            public_domain_fallback,
        ]);
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_compute_privacy_placeholder(self)` (calendar_event.py:471).
    pub async fn _compute_privacy_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let field = recs.class().get_field("effective_privacy")?;
        // Python: `dict(self._fields['effective_privacy']._description_selection(self.env))`
        let selection: HashMap<String, String> = selection_description_selection(field, recs)
            .await?
            .into_iter()
            .collect();
        for event in recs.iter() {
            let effective_privacy = event.get("effective_privacy").await?;
            let placeholder = match effective_privacy.as_str() {
                Some(key) => selection.get(key).cloned().unwrap_or_else(|| "User default".to_string()),
                None => "User default".to_string(),
            };
            event.set("privacy_placeholder", placeholder).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_highlighted(self)` (calendar_event.py:476).
    pub async fn _compute_is_highlighted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let active_model = recs.env().context().get("active_model").and_then(Value::as_str);
        if active_model == Some("res.partner") {
            let partner_id = recs.env().context().get("active_id").and_then(Value::as_i64);
            for event in recs.iter() {
                let partners = event.recs("partner_ids").await?;
                // Python: `event.partner_ids.filtered(lambda s: s.id == partner_id)`
                let highlighted = partner_id
                    .map(|pid| partners.ids().iter().any(|id| id.as_i64() == Some(pid)))
                    .unwrap_or(false);
                event.set("is_highlighted", highlighted).await?;
            }
        } else {
            for event in recs.iter() {
                event.set("is_highlighted", false).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_organizer_alone(self)` (calendar_event.py:489): check if
    /// the organizer of the event is the only one who has accepted the event.
    /// It does not apply if the organizer is the only attendee of the event
    /// because it would represent a personnal event. The goal of this field is
    /// to highlight to the user that the others attendees are not available
    /// for this event.
    pub async fn _compute_is_organizer_alone(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let attendees = event.recs("attendee_ids").await?;
            let organizer_partner = event.recs("partner_id").await?;
            let organizer = attendees
                .filtered(|attendee| {
                    let organizer_partner = organizer_partner.clone();
                    Box::pin(async move {
                        let partner = attendee.recs("partner_id").await?;
                        Ok(partner == organizer_partner)
                    })
                })
                .await?;
            // Python: `not any((event.attendee_ids - organizer).filtered(lambda a: a.state != 'declined'))`
            let others = attendees.difference(&organizer)?;
            let not_declined = others
                .filtered(|attendee| {
                    Box::pin(async move { Ok(attendee.get("state").await?.as_str() != Some("declined")) })
                })
                .await?;
            let all_declined = not_declined.is_empty();
            event.set("is_organizer_alone", attendees.len() > 1 && all_declined).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_time(self)` (calendar_event.py:502).
    pub async fn _compute_display_time(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for meeting in recs.iter() {
            let start = meeting.get("start").await?;
            let stop = meeting.get("stop").await?;
            let duration = meeting.get("duration").await?;
            let allday = meeting.get("allday").await?;
            let display_time = ret_value(
                recs.call("_get_display_time", &[start, stop, duration, allday], &Object::new()).await?,
                "_get_display_time",
            )?;
            meeting.set("display_time", display_time).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_dates(self)` (calendar_event.py:507): adapt the value of
    /// start_date(time)/stop_date(time) according to start/stop fields and
    /// allday. Also, compute the duration for not allday meeting ; otherwise
    /// the duration is set to zero, since the meeting last all the day.
    pub async fn _compute_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for meeting in recs.iter() {
            let allday = meeting.get("allday").await?.is_truthy();
            let start = meeting.get("start").await?;
            let stop = meeting.get("stop").await?;
            if allday && start.is_truthy() && stop.is_truthy() {
                let start_date = start.as_datetime().map(|dt| Value::Date(dt.date()));
                let stop_date = stop.as_datetime().map(|dt| Value::Date(dt.date()));
                meeting.set("start_date", start_date.unwrap_or(Value::Bool(false))).await?;
                meeting.set("stop_date", stop_date.unwrap_or(Value::Bool(false))).await?;
            } else {
                meeting.set("start_date", Value::Bool(false)).await?;
                meeting.set("stop_date", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_duration(self)` (calendar_event.py:522).
    pub async fn _compute_duration(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let start = event.get("start").await?;
            let stop = event.get("stop").await?;
            let duration = ret_value(
                recs.call("_get_duration", &[start, stop], &Object::new()).await?,
                "_get_duration",
            )?;
            event.set("duration", duration).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_res_record(self)` (calendar_event.py:527).
    pub async fn _compute_res_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let res_model = event.get("res_model").await?;
            let res_id = event.get("res_id").await?;
            let value = if res_model.is_truthy() && res_id.is_truthy() {
                Value::from(format!("{},{}", res_model.to_string(), res_id.to_string()))
            } else {
                Value::Bool(false)
            };
            event.set("res_record", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_res_record(self)` (calendar_event.py:534).
    pub async fn _inverse_res_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for event in recs.iter() {
            let res_record = event.get("res_record").await?;
            if !res_record.is_truthy() {
                event.set("res_model_id", Value::Bool(false)).await?;
                event.set("res_id", Value::Bool(false)).await?;
                continue;
            }
            // the record format of a Reference value is the `"model,id"`
            // string (fields_reference.rs); Python's `res_record._name` and
            // `.id` are its two halves
            let Some((res_model, res_id)) = reference_parse(&res_record) else {
                return Err(OdooError::internal(format!(
                    "invalid reference value {}",
                    res_record.py_repr()
                )));
            };
            let res_model_id = ret_value(
                recs.env().model("ir.model").call("_get_id", &[v!(res_model.as_str())], &Object::new()).await?,
                "ir.model._get_id",
            )?;
            event.set("res_model_id", res_model_id).await?;
            event.set("res_id", res_id).await?;
        }
        Ok(Ret::None)
    }
}
