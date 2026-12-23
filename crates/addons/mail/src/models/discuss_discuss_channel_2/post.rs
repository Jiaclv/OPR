//! The message-posting side of `discuss.channel`
//! (`discuss_channel.py:1442-1579`): the allowed message parameters and
//! partners, `message_post` with its mention handling, the post hook inviting
//! mentioned partners to the sub-channel, the content update, the access
//! operation of the mail-message machinery and the attachment metadata.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, ids_value_list, rec_ids_value, records_of_value, ret_records, ret_value, value_of_records};

method! {
    /// `_get_allowed_message_params(self)` (discuss_channel.py:1442).
    pub async fn _get_allowed_message_params(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let super_value = cx.call_super(recs, args, kwargs).await?;
        let mut valid = match super_value {
            Ret::Value(value) => value.as_slice().unwrap_or_default().to_vec(),
            _ => return Err(OdooError::internal("_get_allowed_message_params did not return a set")),
        };
        // Python: `... | {"special_mentions", "parent_id"}`
        for name in ["special_mentions", "parent_id"] {
            if !valid.iter().any(|item| item.as_str() == Some(name)) {
                valid.push(Value::from(name));
            }
        }
        Ok(Ret::Value(Value::from_vec(valid)))
    }
}

method! {
    /// `_get_allowed_message_partner_ids(self, partner_ids)`
    /// (discuss_channel.py:1445): ensure only partners having access to the
    /// channel can be mentioned.
    pub async fn _get_allowed_message_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Value = p.get("partner_ids", Value::Null)?;
        p.done()?;
        let env = recs.env();
        let mut partners = env.model("res.partner").browse(super::shared::ids_of_value(&partner_ids));
        if recs.get("channel_type").await?.as_str() == Some("channel") {
            let group_public_id = recs.get("group_public_id").await?;
            if group_public_id.is_truthy() {
                let group_public_id_recs = super::shared::recs_of_value(&group_public_id, &env.model("res.groups"));
                partners = partners
                    .filtered(|partner| {
                        let group_public_id_recs = group_public_id_recs.clone();
                        let partner = partner.clone();
                        Box::pin(async move {
                            // `p.user_ids.all_group_ids & self.group_public_id`
                            // — a non-empty intersection
                            let all_group_ids = partner.recs("user_ids").await?.recs("all_group_ids").await?;
                            Ok(!all_group_ids.intersect(&group_public_id_recs)?.is_empty())
                        })
                    })
                    .await?;
            }
            return Ok(Ret::Value(rec_ids_value_of_partners(&partners)?));
        }
        let partners = env
            .model("discuss.channel.member")
            .search_fetch(
                &Value::from_vec([
                    Value::from_vec([v!("channel_id"), v!("="), recs.id()?.to_value()]),
                    Value::from_vec([v!("partner_id"), v!("in"), partner_ids]),
                ]),
                Some(&["partner_id"]),
                0,
                None,
                None,
            )
            .await?
            .mapped_recs("partner_id")
            .await?;
        Ok(Ret::Value(rec_ids_value_of_partners(&partners)?))
    }
}

/// `partners.ids` as the list of int `Value`s the method returns.
fn rec_ids_value_of_partners(partners: &Records) -> OdooResult<Value> {
    Ok(Value::from_vec(ids_value_list(partners)?))
}

method! {
    /// `message_post(self, *, message_type="notification", partner_ids=None,
    /// **kwargs)` (discuss_channel.py:1464).
    pub async fn message_post(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_type: String = p.get("message_type", "notification".to_string())?;
        let partner_ids: Option<Value> = p.opt("partner_ids")?;
        let mut message_kwargs = p.remaining().1;
        if !matches!(message_type.as_str(), "notification" | "user_notification") {
            recs.call("_update_last_interest_dt", &[], &Object::new()).await?;
        }
        // Python: `if special_mentions := kwargs.pop("special_mentions", []):`
        let special_mentions = message_kwargs.shift_remove("special_mentions");
        if special_mentions.as_ref().is_some_and(Value::is_truthy) {
            let env = recs.env();
            let mut partners = env
                .model("res.partner")
                .browse(partner_ids.as_ref().map(|ids| super::shared::ids_of_value(ids)).unwrap_or_default());
            let partner_members = recs.recs("channel_member_ids").await?.mapped_recs("partner_id").await?;
            let mentions: Vec<&Value> = special_mentions.as_slice().iter().collect();
            if mentions.iter().any(|mention| mention.as_str() == Some("everyone")) {
                partners = partners.union_one(&partner_members)?;
            }
            if mentions.iter().any(|mention| mention.as_str() == Some("here")) {
                // `partner_members.filtered(lambda p: any(u.im_status != "offline"
                //                 for u in p.user_ids))`
                let here = partner_members
                    .filtered(|partner| {
                        let partner = partner.clone();
                        Box::pin(async move {
                            for user in partner.recs("user_ids").await?.iter() {
                                if user.get("im_status").await?.as_str() != Some("offline") {
                                    return Ok(true);
                                }
                            }
                            Ok(false)
                        })
                    })
                    .await?;
                partners = partners.union_one(&here)?;
            }
            message_kwargs.insert("partner_ids".to_string(), rec_ids_value_of_partners(&partners)?);
        }
        if let Some(partner_ids) = partner_ids {
            if partner_ids.is_truthy() {
                let allowed = ret_value(
                    recs.call("_get_allowed_message_partner_ids", &[partner_ids], &Object::new()).await?,
                    "_get_allowed_message_partner_ids",
                )?;
                message_kwargs.insert("partner_ids".to_string(), allowed);
            }
        }
        // mail_post_autofollow=False is necessary to prevent adding followers
        // when using mentions in channels. Followers should not be added to
        // channels, and especially not automatically (because channel membership
        // should be managed with discuss.channel.member instead).
        // The current client code might be setting the key to True on sending
        // message but it is only useful when targeting customers in chatter.
        // This value should simply be set to False in channels no matter what.
        let recs = recs.with_context(vals! {
            "mail_post_autofollow_author_skip": v!(true),
            "mail_post_autofollow": v!(false),
        });
        // Python: `super().message_post(message_type=message_type, **kwargs)`
        message_kwargs.insert("message_type".to_string(), v!(message_type));
        cx.call_super(&recs, &[], &message_kwargs).await
    }
}

method! {
    /// `_message_post_after_hook(self, message)` (discuss_channel.py:1491).
    pub async fn _message_post_after_hook(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        p.done()?;
        let env = recs.env();
        let message = match records_of_value(env, &message_value)? {
            Some(message) => message,
            None => env.model("mail.message"),
        };
        // Automatically set the message posted by the current user as seen for
        // themselves.
        let self_member_id = recs.recs("self_member_id").await?;
        let is_current_user_or_guest_author = message.get("is_current_user_or_guest_author").await?.is_truthy();
        if !self_member_id.is_empty() && is_current_user_or_guest_author {
            self_member_id
                .call("_set_last_seen_message", &[value_of_records(&message)], &vals! {"notify": v!(false)})
                .await?;
            self_member_id
                .call(
                    "_set_new_message_separator",
                    &[Value::Int(message.id()?.as_i64().unwrap_or_default() + 1)],
                    &Object::new(),
                )
                .await?;
        }
        // Invite mentioned partners to sub-channel.
        let parent_channel_id = recs.recs("parent_channel_id").await?;
        let message_partner_ids = message.recs("partner_ids").await?;
        if !parent_channel_id.is_empty() && !message_partner_ids.is_empty() {
            let members = env
                .model("discuss.channel.member")
                .search(
                    &Value::from_vec([
                        Value::from_vec([v!("channel_id"), v!("="), parent_channel_id.id()?.to_value()]),
                        Value::from_vec([v!("partner_id"), v!("in"), rec_ids_value(&message_partner_ids)?]),
                    ]),
                    0,
                    None,
                    None,
                )
                .await?;
            // `def wants_channel_notifications(partner): return not
            //  partner.user_ids or any(user.res_users_settings_id.
            //  channel_notifications != "no_notif" for user in partner.user_ids)`
            fn wants_channel_notifications(partner: &Records) -> odoo_orm::models_recordset::BoxedPredicate<'_> {
                let partner = partner.clone();
                Box::pin(async move {
                    let users = partner.recs("user_ids").await?;
                    if users.is_empty() {
                        return Ok(true);
                    }
                    for user in users.iter() {
                        let notifications = user.recs("res_users_settings_id").await?.get("channel_notifications").await?;
                        if notifications.as_str() != Some("no_notif") {
                            return Ok(true);
                        }
                    }
                    Ok(false)
                })
            }
            let mut to_invite = members
                .filtered(|m| {
                    let m = m.clone();
                    Box::pin(async move {
                        let custom_notifications = m.get("custom_notifications").await?;
                        if custom_notifications.is_truthy() {
                            Ok(custom_notifications.as_str() != Some("no_notif"))
                        } else {
                            wants_channel_notifications(&m.recs("partner_id").await?).await
                        }
                    })
                })
                .await?
                .mapped_recs("partner_id")
                .await?;
            if parent_channel_id.get("channel_type").await?.as_str() == Some("channel") {
                let uninvited = message_partner_ids.difference(&members.mapped_recs("partner_id").await?)?;
                let uninvited = uninvited
                    .filtered(|partner| {
                        let partner = partner.clone();
                        Box::pin(async move { wants_channel_notifications(&partner).await })
                    })
                    .await?;
                to_invite = to_invite.union_one(&uninvited)?;
            }
            recs
                .call(
                    "_add_members",
                    &[],
                    &vals! {"partners": value_of_records(&to_invite)},
                )
                .await?;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_message_update_content(self, message, /, *, partner_ids=None,
    /// **kwargs)` (discuss_channel.py:1520).
    pub async fn _message_update_content(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let partner_ids: Option<Value> = p.opt("partner_ids")?;
        let mut update_kwargs = p.remaining().1;
        if partner_ids.as_ref().is_some_and(Value::is_truthy) {
            let allowed = ret_value(
                recs.call("_get_allowed_message_partner_ids", &[partner_ids.clone().unwrap_or(Value::Bool(false))], &Object::new())
                    .await?,
                "_get_allowed_message_partner_ids",
            )?;
            update_kwargs.insert("partner_ids".to_string(), allowed);
        }
        let new_args = [message_value.clone()];
        cx.call_super(recs, &new_args, &update_kwargs).await?;
        recs.call("_bus_send_attachment_ownership", &[message_value], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_check_can_update_message_content(self, message)`
    /// (discuss_channel.py:1526): don't call super in this override as we want
    /// to ignore the mail.thread behavior completely.
    pub async fn _check_can_update_message_content(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        p.done()?;
        let message = match records_of_value(recs.env(), &message_value)? {
            Some(message) => message,
            None => recs.env().model("mail.message"),
        };
        if message.get("message_type").await?.as_str() != Some("comment") {
            return Err(OdooError::user(
                "Only messages type comment can have their content updated on model 'discuss.channel'",
            ));
        }
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `_mail_get_operation_for_mail_message_operation(self, message_operation)`
    /// (discuss_channel.py:1531): override to ensure create is not allowed in
    /// read-only channels.
    pub async fn _mail_get_operation_for_mail_message_operation(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_operation: String = p.get("message_operation", String::new())?;
        p.done()?;
        if message_operation == "write" {
            // no specific ORM rights, controllers are used instead
            return Ok(Ret::Value(v!([])));
        }
        if message_operation == "create" {
            use odoo_orm::domains::{CondValue, Domain};
            let domain = Domain::condition("is_readonly", "=", CondValue::from_value(Value::Bool(false)))
                .or_(Domain::condition("can_self_edit_readonly_channel", "=", CondValue::from_value(v!(true))));
            // Python: `[(Domain(...) | Domain(...), "read")]` — the pair of the
            // domain (its legacy list form) and the operation
            return Ok(Ret::Value(Value::from_vec([Value::from_vec([
                Value::from_vec(domain.iter_legacy()),
                v!("read"),
            ])])));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_create_attachments_for_post(self, values_list, extra_list)`
    /// (discuss_channel.py:1546): create voice metadata from meta information.
    pub async fn _create_attachments_for_post(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values_list: Value = p.get("values_list", Value::Null)?;
        let extra_list: Value = p.get("extra_list", Value::Null)?;
        p.done()?;
        let new_args = [values_list, extra_list.clone()];
        let attachments = ret_records(
            cx.call_super(recs, &new_args, kwargs).await?,
            "_create_attachments_for_post",
        )?;
        // `voice = attachments.env['ir.attachment']` — keep env, notably for
        // potential sudo
        let mut voice = recs.env().model("ir.attachment");
        for (attachment, extra) in attachments.iter().zip(extra_list.as_slice().unwrap_or_default()) {
            // `(cid, name, token, info)` — the info dict carries the metadata
            let info = extra.as_slice().and_then(|parts| parts.get(3)).cloned().unwrap_or(Value::Bool(false));
            if info.as_object().and_then(|info| info.get("voice")).is_some_and(Value::is_truthy) {
                voice = voice.union_one(&attachment)?;
            }
        }
        if !voice.is_empty() {
            voice.call("_set_voice_metadata", &[], &Object::new()).await?;
        }
        Ok(Ret::Records(attachments))
    }
}

method! {
    /// `_message_subscribe(self, partner_ids=None, subtype_ids=None,
    /// customer_ids=None)` (discuss_channel.py:1557): do not allow follower
    /// subscription on channels. Only members are considered.
    pub async fn _message_subscribe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _partner_ids: Option<Value> = p.opt("partner_ids")?;
        let _subtype_ids: Option<Value> = p.opt("subtype_ids")?;
        let _customer_ids: Option<Value> = p.opt("customer_ids")?;
        p.done()?;
        let _ = recs;
        Err(OdooError::user(
            "Adding followers on channels is not possible. Consider adding members instead.",
        ))
    }
}

method! {
    /// `_should_invite_members_to_join_call(self)` (discuss_channel.py:1561).
    pub async fn _should_invite_members_to_join_call(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let rtc_session_ids = recs.recs("rtc_session_ids").await?;
        let should = rtc_session_ids.len() == 1 && recs.get("channel_type").await?.as_str() != Some("channel");
        Ok(Ret::Value(v!(should)))
    }
}

method! {
    /// `_get_access_action(self, access_uid=None, force_website=False)`
    /// (discuss_channel.py:1565): redirect to Discuss instead of form view.
    pub async fn _get_access_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _access_uid: Option<Value> = p.opt("access_uid")?;
        let force_website: bool = p.get("force_website", false)?;
        p.done()?;
        recs.ensure_one()?;
        let is_internal = ret_value(
            recs.env().user().call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?
        .is_truthy();
        if !is_internal || force_website {
            return Ok(Ret::Value(v!({
                "type": "ir.actions.act_url",
                "url": format!("/discuss/channel/{}", db_id(&recs.id()?)?),
                "target": "self",
                "target_type": "public",
            })));
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_url",
            "url": format!("/odoo/action-mail.action_discuss?active_id={}", db_id(&recs.id()?)?),
            "target": "self",
        })))
    }
}
