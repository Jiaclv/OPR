//! The action and mailing methods of `calendar.event`
//! (`calendar_event.py:1495-1597`, unit calendar-mdl-calendar_event_2): the
//! frontend action stubs, the composer action, the mass deletion / archive
//! actions and the overridable mail-skip getter.

use std::cmp::Ordering;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{rec_ids_value, ret_records, ret_value};

method! {
    /// `set_discuss_videocall_location(self)` (calendar_event.py:1500): dummy
    /// method. this method is intercepted in the frontend and the value is set
    /// locally.
    pub async fn set_discuss_videocall_location(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `clear_videocall_location(self)` (calendar_event.py:1504): dummy
    /// method. this method is intercepted in the frontend and the value is set
    /// locally.
    pub async fn clear_videocall_location(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `action_open_calendar_event(self)` (calendar_event.py:1507).
    pub async fn action_open_calendar_event(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let res_model = recs.get("res_model").await?;
        let res_id = recs.get("res_id").await?;
        if res_model.is_truthy() && res_id.is_truthy() {
            // Python: `self.env[self.res_model].browse(self.res_id).get_record_default_action()`
            let res_id = res_id
                .as_i64()
                .ok_or_else(|| OdooError::internal(format!("event res_id is not an id: {}", res_id.py_repr())))?;
            let target = recs.env().model(&res_model.to_string()).browse(Id::Db(res_id));
            return target.call("get_record_default_action", &[], &Object::new()).await;
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `action_sendmail(self)` (calendar_event.py:1512).
    pub async fn action_sendmail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().user().get("email").await?.is_truthy() {
            let attendee_ids = recs.recs("attendee_ids").await?;
            let template = recs.env().ref_("calendar.calendar_template_meeting_invitation", false).await?;
            let template_value = match &template {
                Some(template) => rec_ids_value(template)?,
                None => Value::Bool(false),
            };
            attendee_ids.call("_notify_attendees", &[template_value], &Object::new()).await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `action_open_composer(self)` (calendar_event.py:1519).
    pub async fn action_open_composer(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.recs("partner_ids").await?.is_empty() {
            return Err(OdooError::user("There are no attendees on these events"));
        }
        let template_id = ret_value(
            recs.env()
                .model("ir.model.data")
                .call(
                    "_xmlid_to_res_id",
                    &[v!("calendar.calendar_template_meeting_update")],
                    &vals! {"raise_if_not_found": false},
                )
                .await?,
            "ir.model.data._xmlid_to_res_id",
        )?;
        // The mail is sent with datetime corresponding to the sending user TZ
        // Python: `self.env.context.get('default_composition_mode',
        //          self.env.context.get('composition_mode', 'comment'))`
        let composition_mode = recs
            .env()
            .context()
            .get("default_composition_mode")
            .cloned()
            .or_else(|| recs.env().context().get("composition_mode").cloned())
            .unwrap_or_else(|| v!("comment"));
        let partner_ids = recs.recs("partner_ids").await?;
        let compose_ctx = vals! {
            "default_composition_mode": composition_mode,
            "default_model": "calendar.event",
            "default_res_ids": Value::from_vec(recs.ids().iter().map(Id::to_value)),
            "default_template_id": template_id,
            "default_partner_ids": Value::from_vec(partner_ids.ids().iter().map(Id::to_value)),
            "mail_tz": recs.env().user().get("tz").await?,
        };
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Contact Attendees",
            "view_mode": "form",
            "res_model": "mail.compose.message",
            "views": v!([v!([false, "form"])]),
            "view_id": false,
            "target": "new",
            "context": Value::Object(compose_ctx),
        })))
    }
}

method! {
    /// `action_join_video_call(self)` (calendar_event.py:1544).
    pub async fn action_join_video_call(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let videocall_location = recs.get("videocall_location").await?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_url",
            "url": videocall_location,
            "target": "new",
        })))
    }
}

method! {
    /// `action_join_meeting(self, partner_id)` (calendar_event.py:1551):
    /// method used when an existing user wants to join.
    pub async fn action_join_meeting(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_id: i64 = p.get("partner_id", 0)?;
        p.done()?;
        recs.ensure_one()?;
        let partner = recs.env().model("res.partner").browse(Id::Db(partner_id));
        let partners = recs.recs("partner_ids").await?;
        // Python: `if partner not in self.partner_ids:`
        let already_invited = partner.id().ok().map(|pid| partners.ids().contains(&pid)).unwrap_or(false);
        if !already_invited {
            let partner_id = partner.id()?.to_value();
            recs
                .call("write", &[vals! {"partner_ids": v!([v!([4, partner_id])])}.into()], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_mass_deletion(self, recurrence_update_setting)`
    /// (calendar_event.py:1559).
    pub async fn action_mass_deletion(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let recurrence_update_setting: String = p.get("recurrence_update_setting", String::new())?;
        p.done()?;
        recs.ensure_one()?;
        if recurrence_update_setting == "all_events" {
            let recurrence = recs.recs("recurrence_id").await?;
            let events = recurrence.recs("calendar_event_ids").await?;
            recurrence.call("unlink", &[], &Object::new()).await?;
            events.call("unlink", &[], &Object::new()).await?;
        } else if recurrence_update_setting == "future_events" {
            // Python: `self.recurrence_id.calendar_event_ids.filtered(lambda ev: ev.start >= self.start)`
            let start = recs.get("start").await?;
            let recurrence_events = recs.recs("recurrence_id").await?.recs("calendar_event_ids").await?;
            let future_events = recurrence_events
                .filtered(|event| {
                    let start = start.clone();
                    Box::pin(async move {
                        let event_start = event.get("start").await?;
                        Ok(event_start.py_cmp(&start) != Some(Ordering::Less))
                    })
                })
                .await?;
            future_events.call("unlink", &[], &Object::new()).await?;
        } else if recurrence_update_setting == "self_only" {
            recs.call("unlink", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_mass_archive(self, recurrence_update_setting)`
    /// (calendar_event.py:1571): the aim of this action purpose is to be
    /// called from sync calendar module when mass deletion is not possible.
    pub async fn action_mass_archive(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let recurrence_update_setting: String = p.get("recurrence_update_setting", String::new())?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `self._get_archive_values()` (calendar_event.py:1809, unit 3)
        let archive_values = ret_value(
            recs.call("_get_archive_values", &[], &Object::new()).await?,
            "_get_archive_values",
        )?;
        if recurrence_update_setting == "all_events" {
            let events = recs.recs("recurrence_id").await?.recs("calendar_event_ids").await?;
            events.call("write", &[archive_values], &Object::new()).await?;
        } else if recurrence_update_setting == "future_events" {
            // Python: `self.recurrence_id._stop_at(self)` (calendar_event.py, unit 3)
            let detached_events = ret_records(
                recs.recs("recurrence_id").await?.call("_stop_at", &[rec_ids_value(recs)?], &Object::new()).await?,
                recs,
                "calendar.recurrence._stop_at",
            )?;
            detached_events.call("write", &[archive_values], &Object::new()).await?;
        } else if recurrence_update_setting == "self_only" {
            recs
                .call("write", &[vals! {"active": false, "recurrence_update": "self_only"}.into()], &Object::new())
                .await?;
            let recurrence = recs.recs("recurrence_id").await?;
            let recurrence_events = recurrence.recs("calendar_event_ids").await?;
            if recurrence_events.is_empty() {
                recurrence.call("unlink", &[], &Object::new()).await?;
            } else {
                // Python: `elif self == self.recurrence_id.base_event_id:`
                let base_event = recurrence.recs("base_event_id").await?;
                if *recs == base_event {
                    recurrence.call("_select_new_base_event", &[], &Object::new()).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_skip_send_mail_status_update(self)` (calendar_event.py:1595):
    /// overridable getter to identify whether to send invitation/cancelation
    /// emails.
    pub async fn _skip_send_mail_status_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(recs.get("is_draft").await?))
    }
}
