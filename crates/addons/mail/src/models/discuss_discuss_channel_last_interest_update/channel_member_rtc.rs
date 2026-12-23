//! Port of the RTC (voice/video) and read-state helpers of `discuss.channel.member`
//! (`odoo/addons/mail/models/discuss/discuss_channel_member.py` lines 540-862,
//! unit mail-mdl-discuss_discuss_channel_last_interest_update): `_rtc_join_call`,
//! `_join_sfu`, the recording permissions and server info, the leave/sync/invite
//! flows and `_mark_as_read` / `_set_last_seen_message` /
//! `_set_new_message_separator` / the HTML link helpers.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

use super::channel_member::SFU_MODE_THRESHOLD;
use super::{db_id, domain_value, ids_value_list, leaf, rec_ids_value, ret_value};

method! {
    /// `_rtc_join_call(self, store=None, check_rtc_session_ids=None, camera=False)`
    /// (discuss_channel_member.py:544).
    pub async fn _rtc_join_call(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let store: Option<Value> = p.opt("store")?;
        let check_rtc_session_ids: Option<Value> = p.opt("check_rtc_session_ids")?;
        let camera: bool = p.get("camera", false)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `session_domain = []; if self.partner_id: session_domain =
        //     [("partner_id", "=", self.partner_id.id)] elif self.guest_id: ...`
        let partner = recs.recs("partner_id").await?;
        let guest = recs.recs("guest_id").await?;
        let session_domain = if !partner.is_empty() {
            let partner_id = db_id(&partner.id()?)?;
            Value::from_vec([leaf("partner_id", "=", Value::Int(partner_id))])
        } else if !guest.is_empty() {
            let guest_id = db_id(&guest.id()?)?;
            Value::from_vec([leaf("guest_id", "=", Value::Int(guest_id))])
        } else {
            Value::from_vec(Vec::<Value>::new())
        };
        // Python: `user_sessions = self.search(session_domain).rtc_session_ids`
        let user_sessions = recs.search(&session_domain, 0, None, None).await?.recs("rtc_session_ids").await?;
        // Python: `check_rtc_session_ids = (check_rtc_session_ids or []) + user_sessions.ids`
        let mut check_ids: Vec<Value> = check_rtc_session_ids
            .filter(Value::is_truthy)
            .and_then(|value| value.as_slice().map(<[Value]>::to_vec))
            .unwrap_or_default();
        check_ids.extend(ids_value_list(&user_sessions)?);
        // Python: `self.channel_id._rtc_cancel_invitations(member_ids=self.ids)`
        let channel = recs.recs("channel_id").await?;
        let mut call_kwargs = Object::new();
        call_kwargs.insert("member_ids".to_string(), Value::from_vec(ids_value_list(recs)?));
        channel.call("_rtc_cancel_invitations", &[], &call_kwargs).await?;
        // Python: `user_sessions.unlink()`
        user_sessions.unlink().await?;
        // Python: `rtc_session = self.env['discuss.channel.rtc.session'].create(
        //     {'channel_member_id': self.id, 'is_camera_on': camera})`
        let mut create_vals = Object::new();
        create_vals.insert("channel_member_id".to_string(), Value::Int(db_id(&recs.id()?)?));
        create_vals.insert("is_camera_on".to_string(), Value::Bool(camera));
        let rtc_session = recs.model("discuss.channel.rtc.session").create(vec![create_vals]).await?;
        // Python: `rtc_updates = self._rtc_sync_sessions(check_rtc_session_ids=check_rtc_session_ids)`
        let mut sync_kwargs = Object::new();
        sync_kwargs.insert("check_rtc_session_ids".to_string(), Value::from_vec(check_ids));
        let rtc_updates = ret_value(
            recs.call("_rtc_sync_sessions", &[], &sync_kwargs).await?,
            "discuss.channel.member._rtc_sync_sessions",
        )?;
        // Python: `ice_servers = self.env["mail.ice.server"]._get_ice_servers()`
        let ice_servers = ret_value(
            recs.model("mail.ice.server").call("_get_ice_servers", &[], &Object::new()).await?,
            "mail.ice.server._get_ice_servers",
        )?;
        // Python: `self._join_sfu(ice_servers)`
        recs.call("_join_sfu", &[ice_servers.clone()], &Object::new()).await?;
        if store.as_ref().is_some_and(Value::is_truthy) {
            // Python: `store.add(self.channel_id, "_store_rtc_update_fields", fields_params={...})`,
            // the `Rtc` model values with the recording permissions and the SFU
            // server info (`discuss_channel_member.py:560-589`)
            let _ = (&rtc_session, &rtc_updates, &ice_servers);
            todo!("TODO(port): discuss_channel_member.py:560 uses mail.tools.discuss.Store (mail tools unit)")
        }
        // Python: `if self.channel_id._should_invite_members_to_join_call(): self._rtc_invite_members()`
        let should_invite = ret_value(
            channel.call("_should_invite_members_to_join_call", &[], &Object::new()).await?,
            "discuss.channel._should_invite_members_to_join_call",
        )?;
        if should_invite.is_truthy() {
            recs.call("_rtc_invite_members", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_join_sfu(self, ice_servers=None, force=False)` (discuss_channel_member.py:593).
    pub async fn _join_sfu(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _ice_servers: Option<Value> = p.opt("ice_servers")?;
        let force: bool = p.get("force", false)?;
        p.done()?;
        // Python: `session_count = len(self.channel_id.rtc_session_ids)`
        let channel = recs.recs("channel_id").await?;
        let session_count = channel.recs("rtc_session_ids").await?.len();
        if session_count == 0 || (session_count < 2 && !force) {
            return Ok(Ret::None);
        }
        if session_count < SFU_MODE_THRESHOLD && !force {
            // Python: `if self.channel_id.sfu_channel_uuid: ... = None`
            if channel.get("sfu_channel_uuid").await?.is_truthy() {
                channel.set("sfu_channel_uuid", Value::Null).await?;
                channel.set("sfu_server_url", Value::Null).await?;
            }
            return Ok(Ret::None);
        }
        if channel.get("sfu_channel_uuid").await?.is_truthy() && channel.get("sfu_server_url").await?.is_truthy() {
            return Ok(Ret::None);
        }
        // Python: `sfu_server_url = discuss.get_sfu_url(self.env)`; then the
        // `jwt.sign` + `requests.get(sfu_server_url + "/v1/channel", ...)` call
        // and the per-session `_bus_send` of the new server info
        // (`discuss_channel_member.py:604-632`)
        todo!(
            "TODO(port): discuss_channel_member.py:604 uses mail.tools.discuss.get_sfu_url / mail.tools.jwt / an HTTP client (mail tools units)"
        )
    }
}

method! {
    /// `_get_recording_permissions(self, user, sfu_url=True)`
    /// (discuss_channel_member.py:634).
    pub async fn _get_recording_permissions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let user: Value = p.get("user", Value::Bool(false))?;
        let sfu_url: Value = p.get("sfu_url", Value::Bool(true))?;
        p.done()?;
        // Python: `can_record = bool(user and user._is_internal() and sfu_url)`
        let user_recs = recs.env().model("res.users").browse(super::ids_of_value(&user));
        let mut can_record = !user_recs.is_empty() && sfu_url.is_truthy();
        if can_record {
            let is_internal = ret_value(
                user_recs.call("_is_internal", &[], &Object::new()).await?,
                "res.users._is_internal",
            )?;
            can_record = is_internal.is_truthy();
        }
        let channel = recs.recs("channel_id").await?;
        let can_record_media = if can_record {
            ret_value(
                channel.call("_has_recording_feature", &[], &Object::new()).await?,
                "discuss.channel._has_recording_feature",
            )?
            .is_truthy()
        } else {
            false
        };
        // Python: `{"audioRecording": can_record_media,
        //           "transcription": can_record and channel._has_transcription_feature(),
        //           "videoRecording": can_record_media}`
        let transcription = if can_record {
            ret_value(
                channel.call("_has_transcription_feature", &[], &Object::new()).await?,
                "discuss.channel._has_transcription_feature",
            )?
            .is_truthy()
        } else {
            false
        };
        let mut result = Object::new();
        result.insert("audioRecording".to_string(), Value::Bool(can_record_media));
        result.insert("transcription".to_string(), Value::Bool(transcription));
        result.insert("videoRecording".to_string(), Value::Bool(can_record_media));
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_rtc_server_info(self, rtc_session, ice_servers=None, key=None)`
    /// (discuss_channel_member.py:644): return SFU credentials for the
    /// session's joining user or guest.
    ///
    /// The session creator identifies its user even when another participant
    /// promotes the call to the SFU. Guest sessions omit the user identity.
    pub async fn _get_rtc_server_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let rtc_session: Value = p.get("rtc_session", Value::Bool(false))?;
        let _ice_servers: Option<Value> = p.opt("ice_servers")?;
        let key: Option<Value> = p.opt("key")?;
        p.done()?;
        let channel = recs.recs("channel_id").await?;
        let sfu_channel_uuid = channel.get("sfu_channel_uuid").await?;
        let sfu_server_url = channel.get("sfu_server_url").await?;
        // Python: `if not sfu_channel_uuid or not sfu_server_url: return None`
        if !sfu_channel_uuid.is_truthy() || !sfu_server_url.is_truthy() {
            return Ok(Ret::Value(Value::Null));
        }
        let _ = (&rtc_session, key);
        // Python: `key = discuss.get_derived_sfu_key(self.env, self.channel_id.id)`, the
        // `jwt.sign` of the claims (8 hours) and the returned dict
        // (`discuss_channel_member.py:654-674`)
        todo!(
            "TODO(port): discuss_channel_member.py:655 uses mail.tools.discuss.get_derived_sfu_key / mail.tools.jwt (mail tools units)"
        )
    }
}

method! {
    /// `_rtc_leave_call(self, session_id=None)` (discuss_channel_member.py:676).
    pub async fn _rtc_leave_call(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let session_id: Option<i64> = p.opt("session_id")?;
        p.done()?;
        recs.ensure_one()?;
        let rtc_sessions = recs.recs("rtc_session_ids").await?;
        if !rtc_sessions.is_empty() {
            match session_id {
                Some(session_id) => {
                    // Python: `self.rtc_session_ids.filtered(lambda rec: rec.id == session_id).unlink()`
                    rtc_sessions
                        .filtered(|session| {
                            let session_id = session_id;
                            Box::pin(async move { Ok(session.id()? == Id::Db(session_id)) })
                        })
                        .await?
                        .unlink()
                        .await?;
                }
                None => rtc_sessions.unlink().await?,
            }
        } else {
            // Python: `self.channel_id._rtc_cancel_invitations(member_ids=self.ids)`
            let channel = recs.recs("channel_id").await?;
            let mut call_kwargs = Object::new();
            call_kwargs.insert("member_ids".to_string(), Value::from_vec(ids_value_list(recs)?));
            channel.call("_rtc_cancel_invitations", &[], &call_kwargs).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_rtc_sync_sessions(self, check_rtc_session_ids=None)`
    /// (discuss_channel_member.py:686): synchronize the RTC sessions for self
    /// channel member.
    ///
    /// - Inactive sessions of the channel are deleted.
    /// - Current sessions are returned.
    /// - Sessions given in check_rtc_session_ids that no longer exists
    ///   are returned as non-existing.
    ///
    /// :param list check_rtc_session_ids: list of the ids of the sessions to check
    /// :returns: (current_rtc_sessions, outdated_rtc_sessions)
    /// :rtype: tuple
    pub async fn _rtc_sync_sessions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let check_rtc_session_ids: Option<Value> = p.opt("check_rtc_session_ids")?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `self.channel_id.rtc_session_ids._delete_inactive_rtc_sessions()`
        let current = recs.recs("channel_id").await?.recs("rtc_session_ids").await?;
        current.call("_delete_inactive_rtc_sessions", &[], &Object::new()).await?;
        // Python: `check_rtc_sessions = self.env['discuss.channel.rtc.session'].browse(
        //     [int(check_rtc_session_id) for check_rtc_session_id in (check_rtc_session_ids or [])])`
        let check_ids: Vec<i64> = check_rtc_session_ids
            .filter(Value::is_truthy)
            .and_then(|value| value.as_slice().map(<[Value]>::to_vec))
            .unwrap_or_default()
            .iter()
            .filter_map(Value::to_i64)
            .collect();
        let check_rtc_sessions = recs.model("discuss.channel.rtc.session").browse(check_ids);
        // Python: `return self.channel_id.rtc_session_ids, check_rtc_sessions - self.channel_id.rtc_session_ids`
        // — a tuple of recordsets travels as a pair of id lists (contract §14)
        let outdated = check_rtc_sessions.difference(&current)?;
        Ok(Ret::Value(v!([
            Value::from_vec(ids_value_list(&current)?),
            Value::from_vec(ids_value_list(&outdated)?),
        ])))
    }
}

method! {
    /// `_get_rtc_invite_members_domain(self, member_ids=None)`
    /// (discuss_channel_member.py:703): get the domain used to get the members
    /// to invite to and RTC call on the member's channel.
    ///
    /// :param list member_ids: List of the partner ids to invite.
    pub async fn _get_rtc_invite_members_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let member_ids: Option<Value> = p.opt("member_ids")?;
        p.done()?;
        recs.ensure_one()?;
        use odoo_orm::domains::Domain;
        let channel_id = db_id(&recs.recs("channel_id").await?.id()?)?;
        // Python: `domain = Domain.AND([...])` — the triples and the two
        // sub-domains (the OR over the busy partners and the guest last-poll
        // disjunction, the `"-12H"` relative datetime staying a string until
        // the domain is converted to SQL)
        let domain = Domain::and_all(vec![
            Domain::leaf(&v!("channel_id"), &v!("="), &Value::Int(channel_id))?,
            Domain::leaf(&v!("rtc_inviting_session_id"), &v!("="), &Value::Bool(false))?,
            Domain::leaf(&v!("rtc_session_ids"), &v!("="), &Value::Bool(false))?,
            Domain::or_all(vec![
                Domain::leaf(&v!("partner_id"), &v!("="), &Value::Bool(false))?,
                Domain::leaf(&v!("partner_id.user_ids.manual_im_status"), &v!("!="), &v!("busy"))?,
            ]),
            Domain::leaf(&v!("guest_id"), &v!("="), &Value::Bool(false))?
                .or_(Domain::leaf(&v!("guest_id.presence_ids.last_poll"), &v!(">"), &v!("-12H"))?),
        ]);
        // Python: `if member_ids: domain &= Domain('id', 'in', member_ids)`
        let domain = match member_ids.filter(Value::is_truthy) {
            Some(member_ids) => domain.and_(Domain::condition("id", "in", member_ids)),
            None => domain,
        };
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_rtc_invite_members(self, member_ids=None)` (discuss_channel_member.py:724):
    /// sends invitations to join the RTC call to all connected members of the
    /// thread who are not already invited, if member_ids is set, only the
    /// specified ids will be invited.
    ///
    /// :param list member_ids: list of the partner ids to invite
    pub async fn _rtc_invite_members(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let member_ids: Option<Value> = p.opt("member_ids")?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `members = self.env["discuss.channel.member"].search(
        //     self._get_rtc_invite_members_domain(member_ids))`
        let domain = ret_value(
            recs.call("_get_rtc_invite_members_domain", &[member_ids.unwrap_or(Value::Null)], &Object::new()).await?,
            "discuss.channel.member._get_rtc_invite_members_domain",
        )?;
        let members = recs.model("discuss.channel.member").search(&domain, 0, None, None).await?;
        if !members.is_empty() {
            // Python: `members.rtc_inviting_session_id = self.rtc_session_ids.id`
            let inviting_session_id = recs.recs("rtc_session_ids").await?.ids().first().cloned();
            for member in members.iter() {
                match &inviting_session_id {
                    Some(Id::Db(id)) => member.set("rtc_inviting_session_id", Value::Int(*id)).await?,
                    Some(id @ Id::New(_)) => member.set("rtc_inviting_session_id", id.to_value()).await?,
                    None => member.set("rtc_inviting_session_id", Value::Null).await?,
                }
            }
            // Python: `Store(bus_channel=self.channel_id).add(self.channel_id, lambda res:
            //     res.many("invited_member_ids", "_store_avatar_card_fields", value=members, mode="ADD"))`
            // then the whole web-push notification flow — the parameters, the
            // per-language payloads (with `PUSH_NOTIFICATION_TYPE` /
            // `PUSH_NOTIFICATION_ACTION`) and the
            // `_web_push_send_notification` call (`discuss_channel_member.py:736-785`)
            let _ = ids_value_list(&members);
            todo!(
                "TODO(port): discuss_channel_member.py:736 uses mail.tools.discuss.Store / mail.tools.web_push (mail tools units)"
            );
        }
        Ok(Ret::Records(members))
    }
}

method! {
    /// `_mark_as_read(self, last_message_id)` (discuss_channel_member.py:788):
    /// mark channel as read by updating the seen message id of the current
    /// member as well as its new message separator.
    ///
    /// :param last_message_id: the id of the message to be marked as read.
    pub async fn _mark_as_read(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let last_message_id: i64 = p.get("last_message_id", 0)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `if self.invitation_sent_dt: self.invitation_sent_dt = False`
        // — reading the channel is showing up: the invitation is no longer pending.
        if recs.get("invitation_sent_dt").await?.is_truthy() {
            recs.set("invitation_sent_dt", Value::Bool(false)).await?;
        }
        // Python: `domain = [("model", "=", "discuss.channel"), ("res_id", "=", self.channel_id.id),
        //                     ("id", "<=", last_message_id)]`
        let channel_id = db_id(&recs.recs("channel_id").await?.id()?)?;
        let domain = Value::from_vec([
            leaf("model", "=", "discuss.channel"),
            leaf("res_id", "=", Value::Int(channel_id)),
            leaf("id", "<=", Value::Int(last_message_id)),
        ]);
        // Python: `last_message = self.env['mail.message'].search(domain, order="id DESC", limit=1)`
        let last_message = recs
            .model("mail.message")
            .search(&domain, 0, Some(1), Some("id DESC"))
            .await?;
        if last_message.is_empty() {
            return Ok(Ret::None);
        }
        // Python: `self._set_last_seen_message(last_message)`
        recs.call("_set_last_seen_message", &[rec_ids_value(&last_message)?], &Object::new()).await?;
        // Mark as read only moves forward.
        // Python: `self._set_new_message_separator(max(self.new_message_separator, last_message.id + 1))`
        let separator = recs.get("new_message_separator").await?.to_i64().unwrap_or(0);
        let last_id = db_id(&last_message.id()?)?;
        recs.call("_set_new_message_separator", &[Value::Int(separator.max(last_id + 1))], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_set_last_seen_message(self, message, notify=True)`
    /// (discuss_channel_member.py:811): set the last seen message of the
    /// current member.
    ///
    /// :param message: the message to set as last seen message.
    /// :param notify: whether to send a bus notification relative to the new
    ///     last seen message.
    pub async fn _set_last_seen_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Bool(false))?;
        let notify: bool = p.get("notify", true)?;
        p.done()?;
        recs.ensure_one()?;
        let message_id = super::ids_of_value(&message).first().and_then(Id::as_i64).ok_or_else(|| {
            OdooError::internal("_set_last_seen_message expects a saved mail.message record")
        })?;
        // Python: `bus_channels = self._bus_channels()`
        let mut bus_channels = ret_value(
            recs.call("_bus_channels", &[], &Object::new()).await?,
            "discuss.channel.member._bus_channels",
        )?;
        // Python: `if self.seen_message_id.id < message.id:` — the `.id` of an
        // empty recordset is `None`, which Python cannot compare either
        let seen_message_id = recs.get("seen_message_id").await?;
        let seen_is_older = if seen_message_id.is_truthy() {
            seen_message_id.py_cmp(&Value::Int(message_id)) == Some(std::cmp::Ordering::Less)
        } else {
            return Err(OdooError::internal(
                "'<' not supported between instances of 'NoneType' and 'int' (seen_message_id is unset)",
            ));
        };
        if seen_is_older {
            // Python: `self.write({"seen_message_id": message.id, "last_seen_dt": fields.Datetime.now()})`
            let mut vals = Object::new();
            vals.insert("seen_message_id".to_string(), Value::Int(message_id));
            vals.insert(
                "last_seen_dt".to_string(),
                Value::Datetime(odoo_orm::fields_temporal::datetime_now()),
            );
            recs.write(vals).await?;
            // Python: `if self.channel_id.channel_type in self.channel_id._types_allowing_seen_infos():
            //     bus_channels = self.channel_id`
            let channel = recs.recs("channel_id").await?;
            let channel_type = channel.get("channel_type").await?;
            let types_allowing = ret_value(
                channel.call("_types_allowing_seen_infos", &[], &Object::new()).await?,
                "discuss.channel._types_allowing_seen_infos",
            )?;
            let in_types = types_allowing
                .as_slice()
                .map(|items| items.iter().any(|item| item.py_eq(&channel_type)))
                .unwrap_or(false);
            if in_types {
                bus_channels = rec_ids_value(&channel)?;
            }
        }
        if !notify {
            return Ok(Ret::None);
        }
        // Python: `for bus_channel in bus_channels: Store(bus_channel=bus_channel).add(self, "_store_seen_fields")`
        let _ = bus_channels;
        todo!("TODO(port): discuss_channel_member.py:831 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

method! {
    /// `_set_new_message_separator(self, message_id)` (discuss_channel_member.py:833).
    ///
    /// :param message_id: id of the message above which the new message
    ///     separator should be displayed.
    pub async fn _set_new_message_separator(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_id: i64 = p.get("message_id", 0)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `if message_id == self.new_message_separator:`
        if recs.get("new_message_separator").await?.py_eq(&Value::Int(message_id)) {
            // Python: `bus_last_id = self.env["bus.bus"].sudo()._bus_last_id()`
            let bus_last_id = ret_value(
                recs.model("bus.bus").sudo(true).call("_bus_last_id", &[], &Object::new()).await?,
                "bus.bus._bus_last_id",
            )?;
            // Python: `for bus_channel in self._bus_channels(): Store(bus_channel=bus_channel).add(self, lambda res: (
            //     res.attr("message_unread_counter"), res.attr("message_unread_counter_bus_id", bus_last_id),
            //     res.attr("new_message_separator"), res.from_method("_store_identifying_fields")))`
            let _ = bus_last_id;
            todo!("TODO(port): discuss_channel_member.py:842 uses mail.tools.discuss.Store (mail tools unit)")
        }
        // Python: `self.new_message_separator = message_id`
        recs.set("new_message_separator", Value::Int(message_id)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_html_link_title(self)` (discuss_channel_member.py:854).
    pub async fn _get_html_link_title(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `return self.partner_id.name if self.partner_id else self.guest_id.name`
        let partner = recs.recs("partner_id").await?;
        let title = if partner.is_empty() {
            recs.recs("guest_id").await?.get("name").await?
        } else {
            partner.get("name").await?
        };
        Ok(Ret::Value(title))
    }
}

method! {
    /// `_get_member_html_link(self, *args, **kwargs)` (discuss_channel_member.py:857).
    pub async fn _get_member_html_link(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _ = p.remaining();
        let title = ret_value(
            recs.call("_get_html_link_title", &[], &Object::new()).await?,
            "discuss.channel.member._get_html_link_title",
        )?;
        let partner = recs.recs("partner_id").await?;
        if !partner.is_empty() {
            // Python: `return self.partner_id._get_html_link(
            //     title=f"@{self._get_html_link_title()}", extra_classes="o_mail_redirect")`
            let mut call_kwargs = Object::new();
            call_kwargs.insert("title".to_string(), v!(format!("@{}", title.to_string())));
            call_kwargs.insert("extra_classes".to_string(), v!("o_mail_redirect"));
            let link = ret_value(
                partner.call("_get_html_link", &[], &call_kwargs).await?,
                "res.partner._get_html_link",
            )?;
            return Ok(Ret::Value(link));
        }
        // Python: `return Markup("<strong>%s</strong>") % self.guest_id.name`
        let guest_name = recs.recs("guest_id").await?.get("name").await?;
        Ok(Ret::Value(v!(format!("<strong>{}</strong>", guest_name.to_string()))))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn test_sfumode_threshold_is_shared() {
        assert_eq!(SFU_MODE_THRESHOLD, 3);
    }

    #[tokio::test]
    async fn test_get_rtc_invite_members_domain_shape() {
        // the domain of an empty member recordset: `ensure_one` on an empty
        // recordset fails, which is the Python behaviour too
        use odoo_orm::environments::Environment;
        use odoo_orm::method::MethodCtx;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;
        let member_def = super::super::channel_member::DiscussChannelMember;
        let mut registry = Registry::init("discuss_channel_member_rtc", Vec::new());
        let mut class = ModelClass::new("discuss.channel.member", member_def.meta());
        for field in member_def.fields() {
            let mut field = field;
            field.setup_attrs("discuss.channel.member", &field.name.clone());
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("discuss.channel.member", Arc::new(class));
        let recs = Environment::null_cursor(Arc::new(registry)).model("discuss.channel.member");
        let invite = discuss_channel_member_method("_get_rtc_invite_members_domain");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let result = invite(&recs, &[], &Object::new(), &mut cx).await;
        assert!(result.is_err(), "ensure_one on an empty recordset fails");
    }

    /// The `MethodFn` of a registered method of `discuss.channel.member` (the
    /// methods list lives in `channel_member`).
    fn discuss_channel_member_method(name: &str) -> odoo_orm::method::MethodFn {
        super::super::channel_member::DiscussChannelMember
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }
}
