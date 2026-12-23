//! The RTC side of `discuss.channel` (`discuss_channel.py:1145-1239`): the
//! today-bounds and meeting domains of the RTC flows, the call notification
//! tag, the recording feature flags and address, and the invitation
//! cancellation.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, rec_ids_value, ret_value};

/// `PUSH_NOTIFICATION_TYPE.CANCEL` (mail/tools/web_push.py:36) — the push
/// notification type the cancellation payload carries.
const PUSH_NOTIFICATION_TYPE_CANCEL: &str = "CANCEL";

method! {
    /// `_get_today_bounds(self)` (discuss_channel.py:1145): start and end of
    /// the current day of the user asking, in UTC.
    pub async fn _get_today_bounds(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
        let tz = recs.env().tz();
        use chrono::TimeZone as _;
        let bounds = [chrono::NaiveTime::MIN, chrono::NaiveTime::from_hms_micro_opt(23, 59, 59, 999_999).unwrap()];
        let utc_bounds: Vec<Value> = bounds
            .into_iter()
            .map(|bound| {
                // Python: `datetime.combine(today, bound,
                //             tzinfo=self.env.tz).astimezone(UTC).replace(tzinfo=None)`
                let local = today.and_time(bound);
                match tz.from_local_datetime(&local).earliest() {
                    Some(local) => Value::Datetime(local.with_timezone(&chrono::Utc).naive_utc()),
                    // no local time for this instant (DST gap): fall back on
                    // the UTC reading of the naive combination
                    None => Value::Datetime(local),
                }
            })
            .collect();
        Ok(Ret::Value(Value::Tuple(utc_bounds)))
    }
}

method! {
    /// `_get_meeting_today_domain(self)` (discuss_channel.py:1153): channels
    /// hosting a meeting that takes place today. An ad-hoc meeting ("Start
    /// Now") takes place the day its channel is created. Python returns a
    /// `Domain`; the port returns its legacy list form.
    pub async fn _get_meeting_today_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let today_bounds = ret_value(
            recs.call("_get_today_bounds", &[], &Object::new()).await?,
            "_get_today_bounds",
        )?;
        let parts = today_bounds.as_slice().unwrap_or_default().to_vec();
        let start_of_day = parts.first().cloned().unwrap_or(Value::Bool(false));
        let end_of_day = parts.get(1).cloned().unwrap_or(Value::Bool(false));
        use odoo_orm::domains::{CondValue, Domain};
        let domain = Domain::condition("default_display_mode", "=", CondValue::from_value(v!("video_full_screen")))
            .and_(Domain::condition("create_date", ">=", CondValue::from_value(start_of_day)))
            .and_(Domain::condition("create_date", "<=", CondValue::from_value(end_of_day)));
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_get_meeting_ongoing_domain(self)` (discuss_channel.py:1163): channels
    /// whose meeting is not over yet. An ad-hoc meeting ("Start Now") lasts as
    /// long as the call it was started for. Python returns a `Domain`; the port
    /// returns its legacy list form.
    pub async fn _get_meeting_ongoing_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        use odoo_orm::domains::{CondValue, Domain};
        let domain = Domain::condition("default_display_mode", "=", CondValue::from_value(v!("video_full_screen")))
            .and_(Domain::condition(
                "call_history_ids",
                "any",
                CondValue::Domain(Box::new(Domain::condition(
                    "end_dt",
                    "=",
                    CondValue::from_value(Value::Bool(false)),
                ))),
            ));
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_get_call_notification_tag(self)` (discuss_channel.py:1170).
    pub async fn _get_call_notification_tag(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(Value::from(format!("call_{}", db_id(&recs.id()?)?))))
    }
}

method! {
    /// `_has_recording_feature(self)` (discuss_channel.py:1174): mail has no
    /// media upload destination; cloud_storage enables it when configured.
    pub async fn _has_recording_feature(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_has_transcription_feature(self)` (discuss_channel.py:1178).
    pub async fn _has_transcription_feature(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_get_recording_address(self)` (discuss_channel.py:1181): return the
    /// recording callback URL for this channel's active call or None.
    pub async fn _get_recording_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let has_recording = ret_value(
            recs.call("_has_recording_feature", &[], &Object::new()).await?,
            "_has_recording_feature",
        )?
        .is_truthy();
        let has_transcription = ret_value(
            recs.call("_has_transcription_feature", &[], &Object::new()).await?,
            "_has_transcription_feature",
        )?
        .is_truthy();
        if !(has_recording || has_transcription) {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // sudo: discuss.call.history - SFU provisioning needs the current call
        // of this accessible channel.
        let call_history = recs
            .env()
            .model("discuss.call.history")
            .sudo(true)
            .search(
                &Value::from_vec([
                    Value::from_vec([v!("channel_id"), v!("="), recs.id()?.to_value()]),
                    Value::from_vec([v!("end_dt"), v!("="), Value::Bool(false)]),
                ]),
                0,
                Some(1),
                None,
            )
            .await?;
        if call_history.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let base_url = ret_value(
            recs.call("get_base_url", &[], &Object::new()).await?,
            "get_base_url",
        )?;
        Ok(Ret::Value(Value::from(format!(
            "{}/mail/rtc/recording/{}",
            base_url,
            db_id(&call_history.id()?)?
        ))))
    }
}

method! {
    /// `_rtc_cancel_invitations(self, member_ids=None)` (discuss_channel.py:1204):
    /// cancels the invitations of the RTC call from all invited members, if
    /// member_ids is provided, only the invitations of the specified members
    /// are canceled.
    ///
    /// :param member_ids: list of the members ids from which the invitation has
    ///     to be removed
    pub async fn _rtc_cancel_invitations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let member_ids: Option<Value> = p.opt("member_ids")?;
        p.done()?;
        recs.ensure_one()?;
        use odoo_orm::domains::{CondValue, Domain};
        let mut channel_member_domain = Domain::condition(
            "channel_id",
            "=",
            CondValue::from_value(recs.id()?.to_value()),
        )
        .and_(Domain::condition(
            "rtc_inviting_session_id",
            "!=",
            CondValue::from_value(Value::Bool(false)),
        ));
        if member_ids.as_ref().is_some_and(Value::is_truthy) {
            channel_member_domain = channel_member_domain.and_(Domain::condition(
                "id",
                "in",
                CondValue::from_value(member_ids.clone().unwrap_or(Value::Bool(false))),
            ));
        }
        let members = recs
            .env()
            .model("discuss.channel.member")
            .search(&Value::from_vec(channel_member_domain.iter_legacy()), 0, None, None)
            .await?;
        members.set("rtc_inviting_session_id", false).await?;
        if !members.is_empty() {
            // Python: `Store(bus_channel=self).add(
            //             self,
            //             lambda res: res.many(
            //                 "invited_member_ids",
            //                 "_store_avatar_card_fields",
            //                 mode="DELETE",
            //                 value=members,
            //             ),
            //         )` — `mail.tools.discuss.Store` has no Rust port yet.
            todo!(
                "TODO(port): discuss_channel.py:1220 needs mail.tools.discuss::Store \
                 (mail/tools/discuss.py is not ported)"
            )
        }
        let partner_ids = members.mapped_recs("partner_id").await?;
        let parameters = ret_value(
            recs.call(
                "_web_push_get_partners_parameters",
                &[rec_ids_value(&partner_ids)?],
                &Object::new(),
            )
            .await?,
            "_web_push_get_partners_parameters",
        )?;

        let parts = parameters.as_slice().unwrap_or_default().to_vec();
        let devices = parts
            .first()
            .map(|value| {
                recs.browse(
                    value.as_slice().unwrap_or_default().iter().filter_map(Value::as_i64).collect::<Vec<i64>>(),
                )
            })
            .unwrap_or_else(|| recs.env().model("mail.push.device"));
        if !devices.is_empty() {
            let private_key = parts.get(1).cloned().unwrap_or(Value::Bool(false));
            let public_key = parts.get(2).cloned().unwrap_or(Value::Bool(false));
            let tag = ret_value(
                recs.call("_get_call_notification_tag", &[], &Object::new()).await?,
                "_get_call_notification_tag",
            )?;
            recs.call(
                "_web_push_send_notification",
                &[rec_ids_value(&devices)?, private_key, public_key],
                &vals! {
                    "payload": vals! {
                        "title": v!(""),
                        "options": vals! {
                            "data": vals! {
                                "type": v!(PUSH_NOTIFICATION_TYPE_CANCEL),
                            },
                            "tag": tag,
                        },
                    },
                },
            )
            .await?;
        }
        Ok(Ret::None)
    }
}
