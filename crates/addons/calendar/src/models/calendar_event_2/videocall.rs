//! The videocall-channel methods and the privacy/search domains of
//! `calendar.event` (`calendar_event.py:1357-1493`, unit
//! calendar-mdl-calendar_event_2): keeping the Discuss channel of a meeting in
//! line with its name and schedule, and the default-privacy domain.
//!
//! `discuss.channel` and `calendar.calendar` belong to other units: every call
//! to them is dynamic, and recordsets cross as ids.

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, domain_value, rec_ids_value, ret_records, ret_value};

method! {
    /// `_ensure_videocall_channels(self)` (calendar_event.py:1357): create the
    /// Discuss channel of the meetings holding a Discuss video call link but
    /// no channel yet, so that the meeting shows up in the Discuss "Meetings"
    /// tab and its invitation link is usable right away rather than only once
    /// an attendee opens `videocall_location`.
    ///
    /// Meetings that are already over are skipped: their channel would only
    /// clutter Discuss.
    pub async fn _ensure_videocall_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let events = ret_records(
            recs.call("_filtered_persistent", &[], &Object::new()).await?,
            recs,
            "_filtered_persistent",
        )?;
        // A freshly created occurrence of a recurrence copies the link of its base event and
        // only gets its own access token once `videocall_location` is recomputed: force that
        // before reading it, otherwise the copied value would be frozen for good.
        events.flush_recordset(Some(&["videocall_location"])).await?;
        let now = odoo_orm::fields_temporal::datetime_now();
        for event in events.iter() {
            if !event.recs("videocall_channel_id").await?.is_empty()
                || event.get("videocall_source").await?.as_str() != Some("discuss")
            {
                continue;
            }
            let stop = event.get("stop").await?;
            if stop.is_truthy() && stop.as_datetime().is_some_and(|stop| stop < now) {
                continue;
            }
            if event.get("recurrency").await?.is_truthy() && event.recs("recurrence_id").await?.is_empty() {
                continue;
            }
            if event.get("is_draft").await?.is_truthy() {
                continue;
            }
            event.call("_create_videocall_channel", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_sync_videocall_channels(self)` (calendar_event.py:1382): keep the
    /// Discuss channel of a meeting in line with its name and schedule. The
    /// channel exists from the moment the video call link is added, so it
    /// outlives any later edit of the meeting.
    ///
    /// Resolved from the channel rather than from `self`, because editing a
    /// whole recurrence archives the edited occurrence and moves the new
    /// values to a freshly recreated one (see `_rewrite_recurrence`): `self`
    /// would then hand back the values from before the edit. A channel is
    /// shared by the whole recurrence and every occurrence carries the same
    /// name, so any of its live meetings is a fit. Renaming a single
    /// occurrence hence leaves the shared channel on the name of the series,
    /// on purpose.
    pub async fn _sync_videocall_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // sudo: discuss.channel: whoever may edit the meeting keeps its channel, and the
        // meetings it is read back from, in line even when not a member of it.
        let events = ret_records(
            recs.call("_filtered_persistent", &[], &Object::new()).await?,
            recs,
            "_filtered_persistent",
        )?;
        let channels = events.recs("videocall_channel_id").await?.sudo(true);
        for channel in channels.iter() {
            // Python: `meeting = channel.calendar_event_ids[:1]`
            let meetings = channel.recs("calendar_event_ids").await?;
            let Some(id) = meetings.ids().first().cloned() else { continue };
            let meeting = meetings.browse(id);
            channel.set("name", meeting.get("name").await?).await?;
            let description = ret_value(
                meeting.call("_get_videocall_channel_description", &[], &Object::new()).await?,
                "_get_videocall_channel_description",
            )?;
            channel.call("channel_change_description", &[description], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_videocall_channel_description(self)` (calendar_event.py:1403):
    /// when the meeting takes place, as shown in the description of its
    /// Discuss channel: the recurrence rule for a recurring meeting, the date
    /// and time otherwise.
    pub async fn _get_videocall_channel_description(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let recurrence = recs.recs("recurrence_id").await?;
        let name = if recurrence.is_empty() { Value::Bool(false) } else { recurrence.get("name").await? };
        // Python: `self.recurrence_id.name or self.display_time`
        let description = if name.is_truthy() { name } else { recs.get("display_time").await? };
        Ok(Ret::Value(description))
    }
}

method! {
    /// `_create_videocall_channel(self)` (calendar_event.py:1409).
    pub async fn _create_videocall_channel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.get("recurrency").await?.is_truthy() {
            // check if any of the events have videocall_channel_id, if not create one
            let recurrence = recs.recs("recurrence_id").await?;
            let recurrence_id =
                if recurrence.is_empty() { Value::Bool(false) } else { Value::Int(db_id(&recurrence.id()?)?) };
            let event_with_channel = ret_records(
                recs.env()
                    .model("calendar.event")
                    .call(
                        "search",
                        &[v!([v!(["recurrence_id", "=", recurrence_id]), v!(["videocall_channel_id", "!=", false])])],
                        &vals! {"limit": 1},
                    )
                    .await?,
                recs,
                "calendar.event.search",
            )?;
            if !event_with_channel.is_empty() {
                let channel = event_with_channel.recs("videocall_channel_id").await?;
                recs.set("videocall_channel_id", rec_ids_value(&channel)?).await?;
                return Ok(Ret::None);
            }
        }
        let name = recs.get("name").await?;
        // Python: `self.partner_ids.user_ids`
        let users = recs.recs("partner_ids").await?.recs("user_ids").await?;
        let videocall_channel = ret_records(
            recs.call("_create_videocall_channel_id", &[name, rec_ids_value(&users)?], &Object::new()).await?,
            recs,
            "_create_videocall_channel_id",
        )?;
        recs.set("videocall_channel_id", rec_ids_value(&videocall_channel)?).await?;
        let description = ret_value(
            recs.call("_get_videocall_channel_description", &[], &Object::new()).await?,
            "_get_videocall_channel_description",
        )?;
        videocall_channel.call("channel_change_description", &[description], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_create_videocall_channel_id(self, name, users)` (calendar_event.py:1424).
    pub async fn _create_videocall_channel_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: Value = p.get("name", Value::Bool(false))?;
        let users: Value = p.get("users", Value::Bool(false))?;
        p.done()?;
        // Python: `self.env["discuss.channel"]._create_group(users,
        //          default_display_mode="video_full_screen", name=name)`
        let videocall_channel = ret_records(
            recs.env()
                .model("discuss.channel")
                .call(
                    "_create_group",
                    &[users],
                    &vals! {"default_display_mode": "video_full_screen", "name": name.clone()},
                )
                .await?,
            recs,
            "discuss.channel._create_group",
        )?;
        // if recurrent event, set channel to all other records of the same recurrency
        if recs.get("recurrency").await?.is_truthy() {
            let recurrence = recs.recs("recurrence_id").await?;
            let recurrence_id =
                if recurrence.is_empty() { Value::Bool(false) } else { Value::Int(db_id(&recurrence.id()?)?) };
            let recurrent_events_without_channel = ret_records(
                recs.env()
                    .model("calendar.event")
                    .call(
                        "search",
                        &[v!([v!(["recurrence_id", "=", recurrence_id]), v!(["videocall_channel_id", "=", false])])],
                        &Object::new(),
                    )
                    .await?,
                recs,
                "calendar.event.search",
            )?;
            recurrent_events_without_channel
                .set("videocall_channel_id", rec_ids_value(&videocall_channel)?)
                .await?;
        }
        Ok(Ret::Records(videocall_channel))
    }
}

method! {
    /// `_get_today_domain(self)` (calendar_event.py:1438): meetings taking
    /// place on the current day of the user asking, in their timezone. A
    /// meeting running over several days takes place today as well.
    pub async fn _get_today_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `start_of_day, end_of_day = self.env["discuss.channel"]._get_today_bounds()`
        let bounds = ret_value(
            recs.env().model("discuss.channel").call("_get_today_bounds", &[], &Object::new()).await?,
            "discuss.channel._get_today_bounds",
        )?;
        let items = bounds
            .as_slice()
            .ok_or_else(|| OdooError::internal("discuss.channel._get_today_bounds did not return a pair"))?;
        let start_of_day = items.first().cloned().unwrap_or(Value::Bool(false));
        let end_of_day = items.get(1).cloned().unwrap_or(Value::Bool(false));
        let domain = Domain::condition("start", "<=", CondValue::Value(end_of_day))
            .and_(Domain::condition("stop", ">=", CondValue::Value(start_of_day)));
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_get_default_privacy_domain(self)` (calendar_event.py:1444).
    pub async fn _get_default_privacy_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Sub query user settings from calendars that are not private
        let mut calendar_domain = Domain::new(&v!([
            v!("|"),
            v!(["calendar_default_privacy", "=", "public"]),
            v!("&"),
            v!(["calendar_default_privacy", "=", "members_only"]),
            v!(["calendar_user_id", "!=", false]),
        ]))?;
        let is_internal = ret_value(
            recs.env().user().call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?
        .is_truthy();
        if is_internal {
            calendar_domain = calendar_domain
                .or_(Domain::condition("calendar_default_privacy", "=", CondValue::Value(v!("confidential"))));
        }
        // Python: `self.env['calendar.calendar'].sudo()._search(calendar_domain)` —
        // a `Query`, crossing the dynamic call as its token
        let accessible_calendars = ret_value(
            recs.env()
                .model("calendar.calendar")
                .sudo(true)
                .call("_search", &[domain_value(&calendar_domain)], &Object::new())
                .await?,
            "calendar.calendar._search",
        )?;
        let env_user = recs.env().user();
        let user_id = env_user.get("id").await?;
        let user_partner_id = env_user.recs("partner_id").await?.id()?;
        // Get public events, events the user is attending or organizing, or events the user has calendar access to
        let mut event_domain = Domain::new(&v!([
            v!("|"), v!("|"), v!("|"),
            v!(["privacy", "=", "public"]),
            v!(["user_id", "=", user_id]),
            v!(["partner_ids", "in", user_partner_id.to_value()]),
            v!("&"),
            v!(["privacy", "=", false]), // fallback to calendar privacy
            v!("|"),
            v!("&"),
            v!(["user_id", "=", false]),
            v!(["calendar_id", "=", false]),
            v!(["calendar_id", "in", accessible_calendars]),
        ]))?;
        if is_internal {
            event_domain = event_domain.or_(Domain::condition("privacy", "=", CondValue::Value(v!("confidential"))));
        }
        Ok(Ret::Value(domain_value(&event_domain)))
    }
}

method! {
    /// `_is_event_over(self)` (calendar_event.py:1475): check if the event is
    /// over. This method is used to check if the event should trigger
    /// invitations with Google Calendar.
    ///
    /// :return: True if the event is over, False otherwise
    pub async fn _is_event_over(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let now = odoo_orm::fields_temporal::datetime_now();
        let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
        // For all-day events
        // Python: `return self.stop_date and self.stop_date < today`
        if recs.get("allday").await?.is_truthy() {
            let stop_date = recs.get("stop_date").await?;
            let value = match stop_date.as_date() {
                Some(stop_date) => Value::from(stop_date < today),
                None => Value::Bool(false),
            };
            return Ok(Ret::Value(value));
        }
        // For timed events
        let stop = recs.get("stop").await?;
        let value = match stop.as_datetime() {
            Some(stop) => Value::from(stop < now),
            None => Value::Bool(false),
        };
        Ok(Ret::Value(value))
    }
}

method! {
    /// `_before_calendar_cascade_unlink(self)` (calendar_event.py:1491):
    /// override this method to perform actions before the cascade unlink of
    /// the event when deleting a calendar.
    pub async fn _before_calendar_cascade_unlink(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::None)
    }
}
