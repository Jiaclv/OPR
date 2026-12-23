//! Port of `odoo/addons/mail/models/discuss/discuss_channel_rtc_session.py`
//! (unit mail-mdl-discuss_discuss_channel_last_interest_update): the
//! `DiscussChannelRtcSession` model (`discuss.channel.rtc.session`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

use super::{db_id, ids_value_list, leaf, ret_records, ret_value};

/// `class DiscussChannelRtcSession(models.Model)` (discuss_channel_rtc_session.py:17).
pub struct DiscussChannelRtcSession;

impl ModelDef for DiscussChannelRtcSession {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'discuss.channel.rtc.session'`,
        // `_inherit = ["bus.listener.mixin"]`, `_description = 'Mail RTC session'`,
        // `_rec_name = 'channel_member_id'`
        ModelMeta {
            inherit: vec!["bus.listener.mixin".into()],
            ..ModelMeta::new("discuss.channel.rtc.session")
                .description("Mail RTC session")
                .rec_name("channel_member_id")
        }
        // `_channel_member_unique = models.Constraint('UNIQUE(channel_member_id)', ...)`
        .sql_constraint(SqlConstraint::new(
            "channel_member_unique",
            "UNIQUE(channel_member_id)",
            "There can only be one rtc session per channel member",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // channel_member_id = fields.Many2one('discuss.channel.member', required=True, ondelete='cascade')
            FieldDef::many2one("channel_member_id", "discuss.channel.member").required(true).ondelete("cascade"),
            // channel_id = fields.Many2one('discuss.channel', related=..., store=True,
            //     readonly=True, index='btree_not_null')
            FieldDef::many2one("channel_id", "discuss.channel")
                .related("channel_member_id.channel_id")
                .store(true)
                .readonly(true)
                .index(IndexSpec::BTreeNotNull),
            // partner_id = fields.Many2one('res.partner', related=..., string="Partner", store=True, index=True)
            FieldDef::many2one("partner_id", "res.partner")
                .related("channel_member_id.partner_id")
                .string("Partner")
                .store(true)
                .index(true),
            // guest_id = fields.Many2one('mail.guest', related='channel_member_id.guest_id')
            FieldDef::many2one("guest_id", "mail.guest").related("channel_member_id.guest_id"),
            // write_date = fields.Datetime("Last Updated On", index=True)
            FieldDef::datetime("write_date").string("Last Updated On").index(true),
            // the RTC states (discuss_channel_rtc_session.py:30-33)
            FieldDef::boolean("is_screen_sharing_on").string("Is sharing the screen"),
            FieldDef::boolean("is_camera_on").string("Is sending user video"),
            FieldDef::boolean("is_muted").string("Is microphone muted"),
            FieldDef::boolean("is_deaf").string("Has disabled incoming sound"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi def create(self, vals_list) (line 41)
            Method::new("create", create).create_multi(),
            // def unlink(self) (line 69)
            Method::new("unlink", unlink),
            // def _bus_channels(self) (line 100)
            Method::new("_bus_channels", _bus_channels),
            // def _update_and_broadcast(self, values) (line 103)
            Method::new("_update_and_broadcast", _update_and_broadcast),
            // @api.autovacuum def _gc_inactive_sessions(self) (line 115)
            Method::new("_gc_inactive_sessions", _gc_inactive_sessions).autovacuum(true),
            // def action_disconnect(self) (line 123)
            Method::new("action_disconnect", action_disconnect),
            // def _delete_inactive_rtc_sessions(self) (line 144)
            Method::new("_delete_inactive_rtc_sessions", _delete_inactive_rtc_sessions),
            // def _notify_peers(self, notifications) (line 148)
            Method::new("_notify_peers", _notify_peers),
            // def _store_rtc_session_fields(self, res) (line 164)
            Method::new("_store_rtc_session_fields", _store_rtc_session_fields),
            // def _store_extra_fields(self, res) (line 167)
            Method::new("_store_extra_fields", _store_extra_fields),
            // @api.model def _inactive_rtc_session_domain(self) (line 171)
            Method::new("_inactive_rtc_session_domain", _inactive_rtc_session_domain).model(),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (discuss_channel_rtc_session.py:41),
    /// `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_list: Vec<Object> = match &vals_list_value {
            // backward compatibility: a single dict of values
            Value::Object(_) => vec![Object::from_value(&vals_list_value)?],
            items => items
                .as_slice()
                .ok_or_else(|| OdooError::internal("create() expects a list of dicts"))?
                .iter()
                .map(Object::from_value)
                .collect::<OdooResult<Vec<_>>>()?,
        };
        // Python: `stores = Store.Stores()`
        // Python: `rtc_sessions = super().create(vals_list)`
        let vals_arg = Value::from_vec(vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>());
        let rtc_sessions = ret_records(cx.call_super(recs, &[vals_arg], kwargs).await?, recs, "super().create")?;
        // Python: `for channel in rtc_sessions.channel_id.filtered(lambda c: len(c.rtc_session_ids) == 1):`
        for channel in rtc_sessions
            .recs("channel_id")
            .await?
            .filtered(|c| {
                Box::pin(async move { Ok(c.recs("rtc_session_ids").await?.len() == 1) })
            })
            .await?
            .iter()
        {
            // Python: `now = fields.Datetime.now()`
            let now = Value::Datetime(odoo_orm::fields_temporal::datetime_now());
            // sudo - discuss.channel: can bump channel interest on call start.
            // Python: `channel.sudo().last_interest_dt = now`
            channel.sudo(true).set("last_interest_dt", now.clone()).await?;
            // Python: `body = Markup('<div data-oe-type="call" class="o_mail_notification">%s</div>')
            //          % self.env._("%(user)s started a call") % {"user": self.env.user.name}`
            let user_name = recs.env().user().get("name").await?.to_string();
            let body = format!(
                "<div data-oe-type=\"call\" class=\"o_mail_notification\">{user_name} started a call</div>"
            );
            // Python: `message = channel.message_post(body=body, subtype_xmlid="mail.mt_important_notification")`
            let mut post_kwargs = Object::new();
            post_kwargs.insert("body".to_string(), Value::from(body));
            post_kwargs.insert("subtype_xmlid".to_string(), v!("mail.mt_important_notification"));
            let message = ret_records(
                channel.call("message_post", &[], &post_kwargs).await?,
                &channel,
                "discuss.channel.message_post",
            )?;
            // sudo - discuss.call.history: can create call history when call is created.
            // Python: `self.env["discuss.call.history"].sudo().create({...})`
            let mut history_vals = Object::new();
            history_vals.insert("channel_id".to_string(), Value::Int(db_id(&channel.id()?)?));
            history_vals.insert("start_dt".to_string(), now);
            history_vals.insert("start_call_message_id".to_string(), Value::Int(db_id(&message.id()?)?));
            recs.model("discuss.call.history").sudo(true).create(vec![history_vals]).await?;
            // Python: `stores[channel].add(message, ["call_history_ids"])`
            todo!("TODO(port): discuss_channel_rtc_session.py:60 uses mail.tools.discuss.Store.Stores (mail tools unit)");
        }
        // Python: `for rtc_session in rtc_sessions:
        //     stores[rtc_session.channel_id].add(rtc_session.channel_id, "_store_rtc_update_fields",
        //         fields_params={"added": rtc_session})`
        for _rtc_session in rtc_sessions.iter() {
            todo!("TODO(port): discuss_channel_rtc_session.py:62 uses mail.tools.discuss.Store.Stores (mail tools unit)");
        }
        Ok(Ret::Records(rtc_sessions))
    }
}

method! {
    /// `unlink(self)` (discuss_channel_rtc_session.py:69).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `call_ended_channels = self.channel_id.filtered(lambda c: not (c.rtc_session_ids - self))`
        let call_ended_channels = recs
            .recs("channel_id")
            .await?
            .filtered(|c| {
                let self_recs = recs.clone();
                Box::pin(async move {
                    let others = c.recs("rtc_session_ids").await?.difference(&self_recs)?;
                    Ok(others.is_empty())
                })
            })
            .await?;
        for channel in call_ended_channels.iter() {
            // If there is no member left in the RTC call, all invitations are cancelled.
            // Note: invitation depends on field `rtc_inviting_session_id` so the cancel must be
            // done before the delete to be able to know who was invited.
            // Python: `channel._rtc_cancel_invitations()`
            channel.call("_rtc_cancel_invitations", &[], &Object::new()).await?;
            // If there is no member left in the RTC call, we remove the SFU channel uuid as the SFU
            // server will timeout the channel. It is better to obtain a new channel from the SFU server
            // than to attempt recycling a possibly stale channel uuid.
            // Python: `channel.sfu_channel_uuid = False; channel.sfu_server_url = False`
            channel.set("sfu_channel_uuid", Value::Bool(false)).await?;
            channel.set("sfu_server_url", Value::Bool(false)).await?;
        }
        for rtc_session in recs.iter() {
            // Python: `rtc_session._bus_send("discuss.channel.rtc.session/ended", {"sessionId": rtc_session.id})`
            let session_id = db_id(&rtc_session.id()?)?;
            let mut payload = Object::new();
            payload.insert("sessionId".to_string(), Value::Int(session_id));
            rtc_session
                .call(
                    "_bus_send",
                    &[v!("discuss.channel.rtc.session/ended"), Value::Object(payload)],
                    &Object::new(),
                )
                .await?;
            // Python: `stores[rtc_session.channel_id].add(rtc_session.channel_id,
            //     "_store_rtc_update_fields", fields_params={"removed": rtc_session})`
            todo!("TODO(port): discuss_channel_rtc_session.py:87 uses mail.tools.discuss.Store.Stores (mail tools unit)");
        }
        // sudo - dicuss.rtc.call.history: setting the end date of the call
        // after it ends is allowed.
        // Python: `domain = [("channel_id", "in", call_ended_channels.ids), ("end_dt", "=", False)]`
        let domain = Value::from_vec([
            leaf("channel_id", "in", Value::from_vec(ids_value_list(&call_ended_channels)?)),
            leaf("end_dt", "=", Value::Bool(false)),
        ]);
        // Python: `for history in self.env["discuss.call.history"].sudo().search(domain):`
        for history in recs.model("discuss.call.history").sudo(true).search(&domain, 0, None, None).await?.iter() {
            // Python: `history.end_dt = fields.Datetime.now()`
            history.set("end_dt", Value::Datetime(odoo_orm::fields_temporal::datetime_now())).await?;
            // Python: `stores[history.channel_id].add(history, ["duration_hour", "end_dt"])`
            todo!("TODO(port): discuss_channel_rtc_session.py:97 uses mail.tools.discuss.Store.Stores (mail tools unit)");
        }
        // Python: `return super().unlink()`
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_bus_channels(self)` (discuss_channel_rtc_session.py:100).
    pub async fn _bus_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `return self.channel_member_id._bus_channels()`
        Ok(Ret::Value(ret_value(
            recs.recs("channel_member_id").await?.call("_bus_channels", &[], &Object::new()).await?,
            "discuss.channel.member._bus_channels",
        )?))
    }
}

method! {
    /// `_update_and_broadcast(self, values)` (discuss_channel_rtc_session.py:103):
    /// updates the session and notifies all members of the channel of the change.
    pub async fn _update_and_broadcast(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        // Python: `self.write({key: values[key] for key in valid_values if key in values})`
        let mut write_vals = Object::new();
        for key in ["is_screen_sharing_on", "is_camera_on", "is_muted", "is_deaf"] {
            if let Some(value) = values.get(key) {
                write_vals.insert(key.to_string(), value.clone());
            }
        }
        recs.write(write_vals).await?;
        // Python: `Store(self.channel_id, notification_type="discuss.channel.rtc.session/update_and_broadcast",
        //     notification_payload={"channelId": self.channel_id.id}).add(self, "_store_extra_fields")`
        todo!("TODO(port): discuss_channel_rtc_session.py:109 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

method! {
    /// `_gc_inactive_sessions(self)` (discuss_channel_rtc_session.py:116),
    /// `@api.autovacuum`: garbage collect sessions that aren't active anymore,
    /// this can happen when the server or the user's browser crash
    /// or when the user's odoo session ends.
    pub async fn _gc_inactive_sessions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.search(self._inactive_rtc_session_domain()).unlink()`
        let domain = ret_value(
            recs.call("_inactive_rtc_session_domain", &[], &Object::new()).await?,
            "discuss.channel.rtc.session._inactive_rtc_session_domain",
        )?;
        recs.search(&domain, 0, None, None).await?.unlink().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_disconnect(self)` (discuss_channel_rtc_session.py:123).
    pub async fn action_disconnect(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `session_ids_by_channel_by_url = defaultdict(lambda: defaultdict(list))`
        let mut session_ids_by_channel_by_url: Vec<(String, Vec<(String, Vec<i64>)>)> = Vec::new();
        for rtc_session in recs.iter() {
            let channel = rtc_session.recs("channel_id").await?;
            let sfu_channel_uuid = channel.get("sfu_channel_uuid").await?;
            let url = channel.get("sfu_server_url").await?;
            if sfu_channel_uuid.is_truthy() && url.is_truthy() {
                let sfu_channel_uuid = sfu_channel_uuid.to_string();
                let url = url.to_string();
                let session_id = db_id(&rtc_session.id()?)?;
                // `session_ids_by_channel_by_url[url][sfu_channel_uuid].append(rtc_session.id)`
                let url_index = match session_ids_by_channel_by_url.iter().position(|(key, _)| *key == url) {
                    Some(index) => index,
                    None => {
                        session_ids_by_channel_by_url.push((url, Vec::new()));
                        session_ids_by_channel_by_url.len() - 1
                    }
                };
                let by_channel = &mut session_ids_by_channel_by_url[url_index].1;
                match by_channel.iter().position(|(key, _)| *key == sfu_channel_uuid) {
                    Some(index) => by_channel[index].1.push(session_id),
                    None => by_channel.push((sfu_channel_uuid, vec![session_id])),
                }
            }
        }
        // Python: `key = discuss.get_sfu_key(self.env)`; the `requests.Session().post(
        //     url + '/v1/disconnect', data=jwt.sign({'sessionIdsByChannel': ...}, ...), timeout=3)`
        // loop with its warning, and the trailing `self.unlink()`
        // (`discuss_channel_rtc_session.py:130-142`)
        let _ = session_ids_by_channel_by_url;
        todo!(
            "TODO(port): discuss_channel_rtc_session.py:130 uses mail.tools.discuss.get_sfu_key / mail.tools.jwt / an HTTP client (mail tools units)"
        )
    }
}

method! {
    /// `_delete_inactive_rtc_sessions(self)` (discuss_channel_rtc_session.py:144):
    /// deletes the inactive sessions from self.
    pub async fn _delete_inactive_rtc_sessions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.filtered_domain(self._inactive_rtc_session_domain()).unlink()`
        let domain_value = ret_value(
            recs.call("_inactive_rtc_session_domain", &[], &Object::new()).await?,
            "discuss.channel.rtc.session._inactive_rtc_session_domain",
        )?;
        let domain = odoo_orm::domains::Domain::new(&domain_value)?;
        recs.filtered_domain(&domain).await?.unlink().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_notify_peers(self, notifications)` (discuss_channel_rtc_session.py:148):
    /// used for peer-to-peer communication, guarantees that the sender is the
    /// current guest or partner.
    ///
    /// :param notifications: list of tuple with the following elements:
    ///     - target_session_ids: a list of discuss.channel.rtc.session ids
    ///     - content: a string with the content to be sent to the targets
    pub async fn _notify_peers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let notifications: Value = p.get("notifications", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let sender = db_id(&recs.id()?)?;
        // Python: `payload_by_target = defaultdict(lambda: {'sender': self.id, 'notifications': []})`
        // — keyed by the target session id (Python keys by the recordset)
        let mut payload_by_target: Vec<(i64, Vec<Value>)> = Vec::new();
        let items = notifications
            .as_slice()
            .ok_or_else(|| OdooError::internal("_notify_peers expects a list of (ids, content) pairs"))?;
        for item in items {
            let (target_session_ids, content) = match item.as_slice() {
                Some([ids, content]) => (ids.clone(), content.clone()),
                _ => return Err(OdooError::internal("_notify_peers expects (ids, content) pairs")),
            };
            // Python: `for target_session in self.env['discuss.channel.rtc.session']
            //     .browse(target_session_ids).exists():`
            let targets = recs
                .model("discuss.channel.rtc.session")
                .browse(super::ids_of_value(&target_session_ids))
                .exists()
                .await?;
            for target in targets.iter() {
                let target_id = db_id(&target.id()?)?;
                match payload_by_target.iter_mut().find(|(key, _)| *key == target_id) {
                    Some((_, notifications)) => notifications.push(content.clone()),
                    None => payload_by_target.push((target_id, vec![content.clone()])),
                }
            }
        }
        for (target_id, notifications) in payload_by_target {
            // Python: `target._bus_send("discuss.channel.rtc.session/peer_notification", payload)`
            let target = recs.model("discuss.channel.rtc.session").browse(vec![target_id]);
            let mut payload = Object::new();
            payload.insert("sender".to_string(), Value::Int(sender));
            payload.insert("notifications".to_string(), Value::from_vec(notifications));
            target
                .call(
                    "_bus_send",
                    &[v!("discuss.channel.rtc.session/peer_notification"), Value::Object(payload)],
                    &Object::new(),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_store_rtc_session_fields(self, res)` (discuss_channel_rtc_session.py:164).
    pub async fn _store_rtc_session_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `res.one("channel_member_id", "_store_avatar_card_fields")`
        todo!("TODO(port): discuss_channel_rtc_session.py:164 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_extra_fields(self, res)` (discuss_channel_rtc_session.py:167).
    pub async fn _store_extra_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `self._store_rtc_session_fields(res); res.extend(["is_camera_on", "is_deaf",
        //     "is_muted", "is_screen_sharing_on"])`
        todo!("TODO(port): discuss_channel_rtc_session.py:167 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_inactive_rtc_session_domain(self)` (discuss_channel_rtc_session.py:172),
    /// `@api.model`.
    pub async fn _inactive_rtc_session_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `[('write_date', '<', fields.Datetime.now() - relativedelta(minutes=1, seconds=15))]`
        // — one minute and fifteen seconds ago
        let outdated = Value::Datetime(odoo_orm::fields_temporal::datetime_now() - chrono::Duration::seconds(75));
        Ok(Ret::Value(Value::from_vec([leaf("write_date", "<", outdated)])))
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
    fn test_meta_describes_the_python_class() {
        let def = DiscussChannelRtcSession;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("discuss.channel.rtc.session"));
        assert_eq!(meta.description.as_deref(), Some("Mail RTC session"));
        assert_eq!(meta.rec_name.as_deref(), Some("channel_member_id"));
        assert_eq!(meta.inherit, vec!["bus.listener.mixin".to_string()]);
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "channel_member_unique");
        assert_eq!(constraint.definition, "UNIQUE(channel_member_id)");
        assert_eq!(constraint.message, "There can only be one rtc session per channel member");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = DiscussChannelRtcSession.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "channel_member_id",
                "channel_id",
                "partner_id",
                "guest_id",
                "write_date",
                "is_screen_sharing_on",
                "is_camera_on",
                "is_muted",
                "is_deaf",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // channel_member_id: required + ondelete cascade
        let channel_member_id = field("channel_member_id");
        assert_eq!(channel_member_id.comodel(), Some("discuss.channel.member"));
        assert_eq!(channel_member_id.required, Some(true));
        // channel_id: related stored readonly, index btree_not_null
        let channel_id = field("channel_id");
        assert_eq!(channel_id.comodel(), Some("discuss.channel"));
        assert_eq!(channel_id.related.as_deref(), Some("channel_member_id.channel_id"));
        assert_eq!(channel_id.store, Some(true));
        assert_eq!(channel_id.readonly, Some(true));
        assert_eq!(channel_id.index, Some(IndexSpec::BTreeNotNull));
        // partner_id: related stored + indexed + labelled
        let partner_id = field("partner_id");
        assert_eq!(partner_id.related.as_deref(), Some("channel_member_id.partner_id"));
        assert_eq!(partner_id.string.as_deref(), Some("Partner"));
        assert_eq!(partner_id.store, Some(true));
        assert!(partner_id.index.is_some());
        // guest_id: related, not stored
        let guest_id = field("guest_id");
        assert_eq!(guest_id.related.as_deref(), Some("channel_member_id.guest_id"));
        assert_ne!(guest_id.store, Some(true));
        // write_date: indexed, labelled "Last Updated On"
        let write_date = field("write_date");
        assert_eq!(write_date.string.as_deref(), Some("Last Updated On"));
        assert!(write_date.index.is_some());
        // the four RTC booleans
        for name in ["is_screen_sharing_on", "is_camera_on", "is_muted", "is_deaf"] {
            assert_eq!(field(name).ty, FieldType::Boolean, "{name}");
        }
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = DiscussChannelRtcSession.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "create",
                "unlink",
                "_bus_channels",
                "_update_and_broadcast",
                "_gc_inactive_sessions",
                "action_disconnect",
                "_delete_inactive_rtc_sessions",
                "_notify_peers",
                "_store_rtc_session_fields",
                "_store_extra_fields",
                "_inactive_rtc_session_domain",
            ]
        );
        let flags_of = |name: &str| {
            methods
                .iter()
                .find(|m| m.name == name)
                .map(|m| m.flags.clone())
                .unwrap()
        };
        assert!(flags_of("create").create_multi);
        assert!(flags_of("_gc_inactive_sessions").autovacuum);
        assert!(flags_of("_inactive_rtc_session_domain").model);
    }

    /// An empty `discuss.channel.rtc.session` recordset over a bare registry.
    fn test_rtc_session_recs() -> Records {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;
        let mut registry = Registry::init("discuss_channel_rtc_session", Vec::new());
        let mut class = ModelClass::new("discuss.channel.rtc.session", DiscussChannelRtcSession.meta());
        for field in DiscussChannelRtcSession.fields() {
            let mut field = field;
            field.setup_attrs("discuss.channel.rtc.session", &field.name.clone());
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("discuss.channel.rtc.session", Arc::new(class));
        Environment::null_cursor(Arc::new(registry)).model("discuss.channel.rtc.session")
    }

    /// The `MethodFn` of a registered method.
    fn method_fn(name: &str) -> odoo_orm::method::MethodFn {
        DiscussChannelRtcSession
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    #[tokio::test]
    async fn test_inactive_rtc_session_domain_is_75_seconds_old() {
        let recs = test_rtc_session_recs();
        let domain_fn = method_fn("_inactive_rtc_session_domain");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let ret = domain_fn(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        let Ret::Value(value) = ret else { panic!("a domain value") };
        let leaves = value.as_slice().unwrap();
        assert_eq!(leaves.len(), 1);
        let parts = leaves[0].as_slice().unwrap();
        assert_eq!(parts[0], v!("write_date"));
        assert_eq!(parts[1], v!("<"));
        let outdated = parts[2].as_datetime().unwrap();
        let now = odoo_orm::fields_temporal::datetime_now();
        assert_eq!(now - outdated, chrono::Duration::seconds(75));
    }

    #[tokio::test]
    async fn test_notify_peers_requires_one_record() {
        let recs = test_rtc_session_recs();
        let notify = method_fn("_notify_peers");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let notifications = Value::from_vec([
            Value::from_vec([Value::Int(1)]),
            Value::from("offer"),
        ]);
        let result = notify(&recs, &[notifications], &Object::new(), &mut cx).await;
        assert!(result.is_err(), "ensure_one on an empty recordset fails");
    }
}
