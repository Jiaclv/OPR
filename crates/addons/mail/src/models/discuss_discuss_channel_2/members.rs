//! The members management of `discuss.channel` (`discuss_channel.py:851-1139`):
//! the automatic subscription of the group users, `action_unfollow`,
//! `_add_members`, the join notification and the email invitations.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{
    POST_LEAVE_MESSAGE, current_persona, db_id, id_key, leaf, rec_ids_value, records_of_value,
    recs_of_value, ret_records, ret_value, value_of_records,
};

method! {
    /// `_subscribe_users_automatically(self)` (discuss_channel.py:851).
    pub async fn _subscribe_users_automatically(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let new_members_to_create = ret_value(
            recs.call("_subscribe_users_automatically_get_members", &[], &Object::new()).await?,
            "_subscribe_users_automatically_get_members",
        )?;
        if !new_members_to_create.is_truthy() {
            return Ok(Ret::None);
        }
        // `to_create = [{"channel_id": channel_id, "partner_id": partner_id}
        //               for channel_id in new_members_to_create
        //               for partner_id in new_members_to_create[channel_id]]`
        let mut to_create: Vec<Object> = Vec::new();
        let Some(members_by_channel) = new_members_to_create.as_object() else {
            return Ok(Ret::None);
        };
        for (channel_id, partner_ids) in members_by_channel {
            for partner_id in partner_ids.as_slice().unwrap_or_default() {
                // the dict keys are the string form of the channel ids
                let channel_id = channel_id
                    .parse::<i64>()
                    .ok()
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {channel_id}")))?;
                to_create.push(vals! {
                    "channel_id": Value::Int(channel_id),
                    "partner_id": partner_id.clone(),
                });
            }
        }
        // sudo: discuss.channel.member - adding member of other users based on
        // channel auto-subscribe
        let new_members = recs.env().model("discuss.channel.member").sudo(true).create(to_create).await?;
        // Python: `for member, store in new_members._get_member_store_list():
        //             store.add(member.channel_id, "_store_channel_fields").add(
        //                 member,
        //                 lambda res: (
        //                     res.from_method("_store_member_fields"),
        //                     res.attr("unpin_dt"),
        //                 ),
        //             )` — `mail.tools.discuss.Store` has no Rust port yet.
        let _ = new_members;
        todo!(
            "TODO(port): discuss_channel.py:861 needs mail.tools.discuss::Store \
             (mail/tools/discuss.py is not ported)"
        )
    }
}

method! {
    /// `_subscribe_users_automatically_get_members(self)`
    /// (discuss_channel.py:870): return new members per channel ID.
    ///
    /// The port returns the dict with the string form of the channel ids as
    /// keys (`Object` keys are strings).
    pub async fn _subscribe_users_automatically_get_members(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut members_by_channel = Object::new();
        for channel in recs.iter() {
            // `channel.group_ids.all_user_ids.partner_id.filtered(lambda p:
            //  p.active) - channel.channel_partner_ids`
            let group_users = channel.recs("group_ids").await?.recs("all_user_ids").await?;
            let partners = group_users.mapped_recs("partner_id").await?;
            let active = partners
                .filtered(|partner| {
                    let partner = partner.clone();
                    Box::pin(async move { Ok(partner.get("active").await?.is_truthy()) })
                })
                .await?;
            let channel_partner_ids = channel.recs("channel_partner_ids").await?;
            let to_subscribe = active.difference(&channel_partner_ids)?;
            members_by_channel.insert(
                id_key(&channel.id()?),
                Value::from_vec(
                    to_subscribe.ids().iter().map(Id::to_value).collect::<Vec<Value>>(),
                ),
            );
        }
        Ok(Ret::Value(Value::Object(members_by_channel)))
    }
}

method! {
    /// `action_unfollow(self)` (discuss_channel.py:878).
    pub async fn action_unfollow(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // `self.channel_type in self._types_allowing_unfollow()` — the method
        // of discuss_channel.py:1882 (unit discuss_discuss_channel_3).
        let types = ret_value(
            recs.call("_types_allowing_unfollow", &[], &Object::new()).await?,
            "_types_allowing_unfollow",
        )?;
        let channel_type = recs.get("channel_type").await?;
        let allows_unfollow = types
            .as_slice()
            .unwrap_or_default()
            .iter()
            .any(|allowed| allowed.py_eq(&channel_type));
        if allows_unfollow {
            let self_member_id = recs.recs("self_member_id").await?;
            if !self_member_id.is_empty() {
                self_member_id
                    .with_context(vals! {"post_leave_message": POST_LEAVE_MESSAGE})
                    .unlink()
                    .await?;
            } else {
                let (user, guest) = current_persona(recs).await?;
                // `for bus_channel in (user.partner_id or guest)._bus_channels():`
                let bus_user = match &user {
                    Some(user) => user.recs("partner_id").await?,
                    None => recs.env().model("res.partner"),
                };
                let persona = if bus_user.is_empty() {
                    guest.unwrap_or_else(|| recs.env().model("mail.guest"))
                } else {
                    bus_user
                };
                let bus_channels = ret_records(
                    persona.call("_bus_channels", &[], &Object::new()).await?,
                    "_bus_channels",
                )?;
                // Python: `Store(bus_channel=bus_channel).add(self,
                //             {"close_chat_window": True, "isLocallyPinned": False})`
                // — `mail.tools.discuss.Store` has no Rust port yet.
                let _ = bus_channels;
                todo!(
                    "TODO(port): discuss_channel.py:887 needs mail.tools.discuss::Store \
                     (mail/tools/discuss.py is not ported)"
                )
            }
        } else {
            recs.recs("self_member_id").await?.set("unpin_dt", Value::Datetime(odoo_orm::fields_temporal::datetime_now())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_add_members(self, *, guests=None, partners=None, users=None,
    /// create_member_params=None, invite_to_rtc_call=False,
    /// post_joined_message=True, inviting_partner=None, **kwargs)`
    /// (discuss_channel.py:894): adds the given users, partners and guests as
    /// member of self channels. Prefer giving users rather than partners when
    /// possible.
    ///
    /// The recordset keywords travel as `[model, [ids]]` values (contract §13).
    pub async fn _add_members(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let guests_value: Option<Value> = p.opt("guests")?;
        let partners_value: Option<Value> = p.opt("partners")?;
        let users_value: Option<Value> = p.opt("users")?;
        let create_member_params: Option<Object> = p.opt("create_member_params")?;
        let invite_to_rtc_call: bool = p.get("invite_to_rtc_call", false)?;
        let post_joined_message: bool = p.get("post_joined_message", true)?;
        let inviting_partner_value: Option<Value> = p.opt("inviting_partner")?;
        let _ = p.remaining(); // Python: **kwargs
        let env = recs.env();
        // `inviting_partner = inviting_partner or self.env["res.partner"]`
        let inviting_partner = match &inviting_partner_value {
            Some(value) if value.is_truthy() => recs_of_value(value, &env.model("res.partner")),
            _ => env.model("res.partner"),
        };
        // `partners = partners or self.env["res.partner"]`
        let mut partners = match &partners_value {
            Some(value) if value.is_truthy() => recs_of_value(value, &env.model("res.partner")),
            _ => env.model("res.partner"),
        };
        // `if users: partners |= users.partner_id`
        if let Some(users_value) = &users_value {
            if users_value.is_truthy() {
                let users = recs_of_value(users_value, &env.model("res.users"));
                partners = partners.union_one(&users.recs("partner_id").await?)?;
            }
        }
        // `guests = guests or self.env["mail.guest"]`
        let guests = match &guests_value {
            Some(value) if value.is_truthy() => recs_of_value(value, &env.model("mail.guest")),
            _ => env.model("mail.guest"),
        };
        let (current_user, current_guest) = current_persona(recs).await?;
        let mut all_new_members = env.model("discuss.channel.member");
        // `self._get_last_messages().grouped("channel_id")` — the method of
        // discuss_channel.py:2010 (unit discuss_discuss_channel_3); its
        // recordset travels as `[model, [ids]]`.
        let last_messages_value = ret_value(
            recs.call("_get_last_messages", &[], &Object::new()).await?,
            "_get_last_messages",
        )?;
        let last_messages = match records_of_value(env, &last_messages_value)? {
            Some(last_messages) => last_messages,
            None => env.model("mail.message"),
        };
        let last_message_by_channel = last_messages.grouped_field("channel_id").await?;
        for channel in recs.iter() {
            // `existing_members = self.env['discuss.channel.member'].search(
            //      Domain('channel_id', '=', channel.id)
            //      & (Domain('partner_id', 'in', partners.ids)
            //         | Domain('guest_id', 'in', guests.ids)))`
            let existing_members_domain = odoo_orm::domains::Domain::condition(
                "channel_id",
                "=",
                odoo_orm::domains::CondValue::from_value(channel.id()?.to_value()),
            )
            .and_(
                odoo_orm::domains::Domain::condition(
                    "partner_id",
                    "in",
                    odoo_orm::domains::CondValue::from_value(rec_ids_value(&partners)?),
                )
                .or_(odoo_orm::domains::Domain::condition(
                    "guest_id",
                    "in",
                    odoo_orm::domains::CondValue::from_value(rec_ids_value(&guests)?),
                )),
            );
            let existing_members = env
                .model("discuss.channel.member")
                .search(&Value::from_vec(existing_members_domain.iter_legacy()), 0, None, None)
                .await?;
            let create_params = create_member_params.clone().unwrap_or_default();
            let existing_partner_ids = existing_members.mapped_recs("partner_id").await?;
            let mut members_to_create: Vec<Object> = Vec::new();
            for partner in partners.difference(&existing_partner_ids)?.iter() {
                let mut member_vals = create_params.clone();
                member_vals.insert("partner_id".to_string(), partner.id()?.to_value());
                member_vals.insert("channel_id".to_string(), channel.id()?.to_value());
                members_to_create.push(member_vals);
            }
            let existing_guest_ids = existing_members.mapped_recs("guest_id").await?;
            for guest in guests.difference(&existing_guest_ids)?.iter() {
                let mut member_vals = create_params.clone();
                member_vals.insert("guest_id".to_string(), guest.id()?.to_value());
                member_vals.insert("channel_id".to_string(), channel.id()?.to_value());
                members_to_create.push(member_vals);
            }
            // `if last_message := last_message_by_channel.get(channel):
            //      member_vals.setdefault("new_message_separator", last_message.id + 1)`
            let channel_id = db_id(&channel.id()?)?;
            let last_message = last_message_by_channel
                .iter()
                .find_map(|(_, (key, messages))| {
                    if key.as_i64() == Some(channel_id) && !messages.is_empty() {
                        Some(messages.clone())
                    } else {
                        None
                    }
                });
            if let Some(last_message) = &last_message {
                let separator = last_message.id()?.as_i64().unwrap_or_default() + 1;
                for member_vals in &mut members_to_create {
                    member_vals.entry("new_message_separator".to_string()).or_insert(Value::Int(separator));
                }
            }
            let parent = channel.recs("parent_channel_id").await?;
            let new_members = if !parent.is_empty() && parent.has_access("write").await? {
                env.model("discuss.channel.member").sudo(true).create(members_to_create).await?
            } else {
                env.model("discuss.channel.member").create(members_to_create).await?
            };
            all_new_members = all_new_members.union_one(&new_members)?;
            for member in new_members.iter() {
                // Python: `for bus_channel in member._bus_channels():
                //             payload = {...}
                //             if not member.is_self and not self.env.user._is_public():
                //                 payload["invited_by_user_id"] = self.env.user.id
                //             store = Store(bus_channel, notification_type="discuss.channel/joined",
                //                           notification_payload=payload)
                //             store.add(member.channel_id, "_store_channel_fields")
                //             store.add(member, ["unpin_dt"])` — the payload build
                // is portable, the `Store` build is not (mail.tools.discuss.Store
                // has no Rust port yet).
                let is_self = member.get("is_self").await?.is_truthy();
                if !is_self && !ret_value(env.user().call("_is_public", &[], &Object::new()).await?, "res.users._is_public")?.is_truthy() {
                    // `payload["invited_by_user_id"] = self.env.user.id`
                    let _ = env.user().id()?;
                }
                if channel.get("channel_type").await?.as_str() != Some("channel") && post_joined_message {
                    // NOTE(port): Python builds the `Store` before posting the
                    // joined message; the Store gap sits below (see the status
                    // file's Deviations).
                    let notification = ret_value(
                        recs.call("_get_member_join_notification", &[value_of_records(&member)], &Object::new()).await?,
                        "_get_member_join_notification",
                    )?
                    .to_string();
                    let author_id = match inviting_partner.id() {
                        Ok(id) => Value::Int(db_id(&id)?),
                        Err(_) => null,
                    };
                    let channel_of_member = member.recs("channel_id").await?;
                    channel_of_member
                        .call(
                            "message_post",
                            &[],
                            &vals! {
                                "author_id": author_id,
                                "body": format!(
                                    "<div class=\"o_mail_notification\" data-oe-type=\"channel-joined\">{notification}</div>"
                                ),
                                "message_type": v!("notification"),
                                "subtype_xmlid": v!("mail.mt_comment"),
                            },
                        )
                        .await?;
                }
                // the per-member `Store(bus_channel, ...)` of the Python loop
                todo!(
                    "TODO(port): discuss_channel.py:949 needs mail.tools.discuss::Store \
                     (mail/tools/discuss.py is not ported)"
                )
            }
            if !new_members.is_empty() {
                // Python: `stores[channel].add(channel, ["member_count"])`
                //          `stores[channel].add(new_members, "_store_member_fields")`
                if channel.get("channel_type").await?.as_str() == Some("channel") {
                    let invited_partner_ids = new_members
                        .filtered(|m| {
                            let m = m.clone();
                            Box::pin(async move { Ok(!m.get("is_self").await?.is_truthy()) })
                        })
                        .await?
                        .mapped_recs("partner_id")
                        .await?;
                    let parameters = ret_value(
                        channel.call(
                            "_web_push_get_partners_parameters",
                            &[rec_ids_value(&invited_partner_ids)?],
                            &Object::new(),
                        )
                        .await?,
                        "_web_push_get_partners_parameters",
                    )?;
                    // `(devices, private_key, public_key)` — the devices
                    // recordset travels as its ids (contract §13)
                    let parts = parameters.as_slice().unwrap_or_default().to_vec();
                    let devices = parts
                        .first()
                        .map(|value| recs_of_value(value, &env.model("mail.push.device")))
                        .unwrap_or_else(|| env.model("mail.push.device"));
                    if !devices.is_empty() {
                        let icon = format!("/web/image/discuss.channel/{}/avatar_128", channel_id);
                        // `languages = set(devices.partner_id.mapped("lang"))`
                        let mut languages: Vec<Value> = devices.recs("partner_id").await?.mapped("lang").await?;
                        languages.sort_by(|a, b| a.py_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                        languages.dedup_by(|a, b| a.py_eq(b));
                        let mut payload_by_lang = Object::new();
                        for lang in &languages {
                            let channel_lang = channel.with_context(vals! {"lang": lang.clone()});
                            let payload = vals! {
                                "title": channel_lang.get("display_name").await?,
                                "options": vals! {
                                    "body": format!(
                                        "{} has invited you to this channel",
                                        channel_lang
                                            .env()
                                            .user()
                                            .recs("partner_id")
                                            .await?
                                            .get("display_name")
                                            .await?
                                    ),
                                    "data": vals! {
                                        "action": v!("mail.action_discuss"),
                                        "model": v!("discuss.channel"),
                                        "res_id": channel.id()?.to_value(),
                                    },
                                    "icon": v!(icon.clone()),
                                },
                            };
                            payload_by_lang.insert(lang.to_string(), Value::Object(payload));
                        }
                        let private_key = parts.get(1).cloned().unwrap_or(Value::Bool(false));
                        let public_key = parts.get(2).cloned().unwrap_or(Value::Bool(false));
                        channel
                            .call(
                                "_web_push_send_notification",
                                &[rec_ids_value(&devices)?, private_key, public_key],
                                &vals! {"payload_by_lang": Value::Object(payload_by_lang)},
                            )
                            .await?;
                    }
                }
            }
            // Python: `if existing_members and (bus_channel := current_user or
            //             current_guest):
            //             stores[bus_channel].add(channel, ["member_count"])
            //             stores[bus_channel].add(existing_members,
            //                                     "_store_member_fields")`
            // — part of the same Store gap (the members were created above and
            // the joined notification posted).
            let _ = (&existing_members, &current_user, &current_guest);
        }
        if invite_to_rtc_call {
            for channel in recs.iter() {
                // sudo: discuss.channel.rtc.session - reading rtc sessions of current user
                let rtc_sessions = channel.recs("self_member_id").await?.sudo(true).recs("rtc_session_ids").await?;
                if !rtc_sessions.is_empty() {
                    // sudo: discuss.channel.rtc.session - current user can invite new members in call
                    channel
                        .recs("self_member_id")
                        .await?
                        .sudo(true)
                        .call("_rtc_invite_members", &[], &vals! {"member_ids": rec_ids_value(&all_new_members)?})
                        .await?;
                }
            }
        }
        Ok(Ret::Records(all_new_members))
    }
}

method! {
    /// `_get_member_join_notification(self, member)` (discuss_channel.py:1006).
    pub async fn _get_member_join_notification(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let member_value: Value = p.get("member", Value::Null)?;
        p.done()?;
        let member = recs_of_value(&member_value, &recs.env().model("discuss.channel.member"));
        if member.get("is_self").await?.is_truthy() {
            return Ok(Ret::Value(v!("joined the channel")));
        }
        let html_link = ret_value(
            member.call("_get_member_html_link", &[], &Object::new()).await?,
            "discuss.channel.member._get_member_html_link",
        )?;
        Ok(Ret::Value(Value::from(format!("invited {} to the channel", html_link))))
    }
}

method! {
    /// `_get_invite_urls_by_emails(self, emails)` (discuss_channel.py:1011):
    /// return {email: invitation_url} for every address to invite. Override to
    /// customise the URL per recipient in a single batch query.
    pub async fn _get_invite_urls_by_emails(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let emails: Value = p.get("emails", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // `hash_sign(self.env(su=True), "mail.invite_email", email)` — the
        // Python helper reads `database.secret` from the superuser environment;
        // the port fetches it through `ir.config_parameter.get_param`.
        let secret = super::computes::database_secret(recs).await?;
        let invitation_url = recs.get("invitation_url").await?;
        let mut urls = Object::new();
        for email in emails.as_slice().unwrap_or_default() {
            let token = odoo_tools::misc::hash_sign("mail.invite_email", email, None, None, secret.as_bytes())?;
            urls.insert(
                email.to_string(),
                Value::from(format!("{}?email_token={}", invitation_url, token)),
            );
        }
        Ok(Ret::Value(Value::Object(urls)))
    }
}

method! {
    /// `get_invite_partner_domain(self)` — `@api.readonly`
    /// (discuss_channel.py:1020): returns the domain of the partners that may
    /// still be invited to this channel.
    pub async fn get_invite_partner_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let is_internal = ret_value(
            recs.env().user().call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?
        .is_truthy();
        if !is_internal || !recs.has_access("read").await? {
            return Err(OdooError::access("You don't have access to invite users to this channel."));
        }
        // `list(self.env["res.partner"]._get_channel_invite_domain(self))` —
        // the channel recordset travels as `[model, [ids]]` (contract §13).
        let domain = ret_value(
            recs
                .env()
                .model("res.partner")
                .call("_get_channel_invite_domain", &[value_of_records(recs)], &Object::new())
                .await?,
            "res.partner._get_channel_invite_domain",
        )?;
        Ok(Ret::Value(Value::from_vec(domain.as_slice().unwrap_or_default().to_vec())))
    }
}

method! {
    /// `invite_by_email(self, emails)` (discuss_channel.py:1027): send channel
    /// invitation emails to a list of email addresses. This creates "pending"
    /// members until the member has joined the conversation. These "pending"
    /// members can have their invitation sent again by email.
    ///
    /// :param emails: list of email addresses to invite.
    pub async fn invite_by_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let emails: Value = p.get("emails", Value::Null)?;
        p.done()?;
        let env = recs.env();
        let is_internal = ret_value(
            env.user().call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?
        .is_truthy();
        if !is_internal || !recs.has_access("read").await? {
            return Err(OdooError::access("You don't have access to invite users to this channel."));
        }
        // `self._allow_invite_by_email()` — the method of
        // discuss_channel.py:1872 (unit discuss_discuss_channel_3).
        if !ret_value(recs.call("_allow_invite_by_email", &[], &Object::new()).await?, "_allow_invite_by_email")?
            .is_truthy()
        {
            let channel_type = recs.get("channel_type").await?;
            return Err(OdooError::user(format!(
                "Inviting by email is not allowed for this channel type ({}).",
                channel_type
            )));
        }
        // `eligible_emails = OrderedSet(norm for email in emails if email and
        //                               (norm := email_normalize(email)))`
        let mut eligible_emails: Vec<String> = Vec::new();
        for email in emails.as_slice().unwrap_or_default() {
            let Some(email) = email.as_str() else { continue };
            if email.is_empty() {
                continue;
            }
            if let Some(norm) = odoo_tools::mail::email_normalize(email, false) {
                if !eligible_emails.contains(&norm) {
                    eligible_emails.push(norm);
                }
            }
        }
        // Removing emails linked to members of this channel, keeping the ones
        // whose invitation is still pending to send them the link again.
        // Python: `Domain("channel_id", "=", self.id) & Domain.OR(
        //              [[(field, "=ilike", email)] for email in eligible_emails
        //               for field in ("guest_id.email", "partner_id.email")])`
        let or_parts = eligible_emails
            .iter()
            .flat_map(|email| {
                ["guest_id.email", "partner_id.email"].into_iter().map(move |field| {
                    odoo_orm::domains::Domain::condition(
                        field,
                        "=ilike",
                        odoo_orm::domains::CondValue::from_value(Value::from(email.as_str())),
                    )
                })
            })
            .collect::<Vec<_>>();
        let mut member_domain = odoo_orm::domains::Domain::condition(
            "channel_id",
            "=",
            odoo_orm::domains::CondValue::from_value(recs.id()?.to_value()),
        )
        .and_(odoo_orm::domains::Domain::or_all(or_parts));
        member_domain = member_domain.and_(odoo_orm::domains::Domain::condition(
            "invitation_sent_dt",
            "=",
            odoo_orm::domains::CondValue::from_value(Value::Bool(false)),
        ));
        let member_mails = env
            .model("discuss.channel.member")
            .search_fetch(
                &Value::from_vec(member_domain.iter_legacy()),
                Some(&["partner_id", "guest_id"]),
                0,
                None,
                None,
            )
            .await?;
        for member in member_mails.iter() {
            let partner_email = member.recs("partner_id").await?.get("email").await?;
            let guest_email = member.recs("guest_id").await?.get("email").await?;
            // `email_normalize(m.partner_id.email or m.guest_id.email)`
            let email = if partner_email.is_truthy() { partner_email } else { guest_email };
            if let Some(norm) = email.as_str().and_then(|email| odoo_tools::mail::email_normalize(email, false)) {
                eligible_emails.retain(|candidate| candidate != &norm);
            }
        }
        // Python: `mail_body = Markup("<p>%s</p>") % self.env._(...) % {
        //              "user_name": self.env.user.name,
        //              "channel_name": self.name,
        //              "strong_start": Markup("<strong>"),
        //              "strong_end": Markup("</strong>")}`
        let user_name = env.user().get("name").await?;
        let channel_name = recs.get("name").await?;
        let mail_body = format!(
            "<p>{} has invited you to the <strong>{}</strong> channel.</p>",
            user_name, channel_name
        );
        let invite_urls = ret_value(
            recs.call(
                "_get_invite_urls_by_emails",
                &[Value::from_vec(eligible_emails.iter().map(Value::from).collect::<Vec<Value>>())],
                &Object::new(),
            )
            .await?,
            "_get_invite_urls_by_emails",
        )?;
        let mut to_create: Vec<Object> = Vec::new();
        for addr in &eligible_emails {
            // Python: `body = self.env["ir.qweb"]._render(
            //              "mail.discuss_channel_invitation_template",
            //              {...}, minimal_qcontext=True)`
            let invitation_url = invite_urls
                .as_object()
                .and_then(|urls| urls.get(addr).cloned())
                .ok_or_else(|| OdooError::internal(format!("KeyError: {addr}")))?;
            let qcontext = vals! {
                "base_url": ret_value(
                    env.model("ir.config_parameter").call("get_base_url", &[], &Object::new()).await?,
                    "ir.config_parameter.get_base_url",
                )?,
                "channel": value_of_records(recs),
                "invitation_url": invitation_url,
                "mail_body": v!(mail_body.clone()),
                "user": value_of_records(&env.user()),
            };
            let body = ret_value(
                env.model("ir.qweb")
                    .call(
                        "_render",
                        &[v!("mail.discuss_channel_invitation_template"), Value::Object(qcontext)],
                        &vals! {"minimal_qcontext": v!(true)},
                    )
                    .await?,
                "ir.qweb._render",
            )?;
            to_create.push(vals! {
                "body_html": body,
                "email_from": env.user().recs("partner_id").await?.get("email_formatted").await?,
                "email_to": v!(addr),
                "message_type": v!("user_notification"),
                "model": v!("discuss.channel"),
                "res_id": recs.id()?.to_value(),
                "subject": format!("{} has invited you to a channel", user_name),
            });
        }
        if to_create.is_empty() {
            return Ok(Ret::None);
        }
        // sudo - mail.mail: internal users having read access to the channel can
        // invite others.
        let mails = env.model("mail.mail").sudo(true).create(to_create).await?;
        let send_result = mails.call("send", &[], &vals! {"raise_exception": v!(true)}).await;
        if let Err(mde) = send_result {
            // Python: `except MailDeliveryException as mde: ... if len(mde.args)
            //          == 2 and isinstance(mde.args[1], ConnectionRefusedError): ...`
            // — the port's errors carry no argument list, so the
            // connection-refused special case is not recognizable (see the
            // status file's Deviations).
            let _ = mde;
            return Err(OdooError::user(
                "There was an error when trying to deliver your Email, please check your configuration.",
            ));
        }
        let invited_emails = eligible_emails.clone();
        // `found_partners = self.env["res.partner"]._find_or_create_from_emails(
        //      invited_emails, no_create=True)` — a list of partner recordsets
        // (possibly empty), travelling as `[model, [ids]]` values.
        let found_partners = ret_value(
            env.model("res.partner")
                .call(
                    "_find_or_create_from_emails",
                    &[Value::from_vec(invited_emails.iter().map(Value::from).collect::<Vec<Value>>())],
                    &vals! {"no_create": v!(true)},
                )
                .await?,
            "res.partner._find_or_create_from_emails",
        )?;
        let mut partners = env.model("res.partner");
        let mut guest_emails: Vec<&String> = Vec::new();
        for (email, partner_value) in invited_emails.iter().zip(found_partners.as_slice().unwrap_or_default()) {
            match records_of_value(env, partner_value)? {
                Some(partner) => partners = partners.union_one(&partner)?,
                None => guest_emails.push(email),
            }
        }
        let guests = env
            .model("mail.guest")
            .search_fetch(
                &Value::from_vec([Value::from_vec([
                    v!("email"),
                    v!("in"),
                    Value::from_vec(
                        guest_emails
                            .iter()
                            .map(|email| Value::from(email.as_str()))
                            .collect::<Vec<Value>>(),
                    ),
                ])]),
                None,
                0,
                None,
                None,
            )
            .await?;
        let known_guest_emails = guests.mapped("email").await?;
        let mut guests_to_create: Vec<Object> = Vec::new();
        for email in &guest_emails {
            let known = known_guest_emails.iter().any(|known| known.as_str() == Some(email.as_str()));
            if !known {
                guests_to_create.push(vals! {
                    "email": Value::from(email.as_str()),
                    "name": Value::from(email.as_str()),
                });
            }
        }
        let guests = if guests_to_create.is_empty() {
            guests
        } else {
            // sudo: mail.guest - internal users only have read access on
            // guests, and the invited addresses back no contact to invite under
            // their own identity.
            guests.union_one(&env.model("mail.guest").sudo(true).create(guests_to_create).await?.sudo(false))?
        };
        let invitation_sent_dt = Value::Datetime(odoo_orm::fields_temporal::datetime_now());
        let create_member_params = vals! {"invitation_sent_dt": invitation_sent_dt.clone()};
        let mut new_members = ret_records(
            recs
                .call(
                    "_add_members",
                    &[],
                    &vals! {
                        "guests": value_of_records(&guests),
                        "create_member_params": Value::Object(create_member_params.clone()),
                        "post_joined_message": v!(false),
                    },
                )
                .await?,
            "discuss.channel._add_members",
        )?;
        new_members = new_members.union_one(&ret_records(
            recs
                .call(
                    "_add_members",
                    &[],
                    &vals! {
                        "partners": value_of_records(&partners),
                        "create_member_params": Value::Object(create_member_params.clone()),
                    },
                )
                .await?,
            "discuss.channel._add_members",
        )?)?;
        let resent_members = env
            .model("discuss.channel.member")
            .sudo(true)
            .search_fetch(
                &Value::from_vec(member_domain_condition_leaves(recs, &guests, &partners, &new_members)?),
                Some(&["invitation_sent_dt"]),
                0,
                None,
                None,
            )
            .await?;
        resent_members.set("invitation_sent_dt", invitation_sent_dt).await?;
        Ok(Ret::None)
    }
}

/// The domain of the "resend" search of `invite_by_email`
/// (discuss_channel.py:1133): `Domain("channel_id", "=", self.id)
/// & (Domain("guest_id", "in", guests.ids) | Domain("partner_id", "in",
/// partners.ids)) & Domain("id", "not in", new_members.ids)`.
fn member_domain_condition_leaves(
    recs: &Records,
    guests: &Records,
    partners: &Records,
    new_members: &Records,
) -> OdooResult<Vec<Value>> {
    Ok(vec![
        v!("&"),
        v!("&"),
        leaf("channel_id", "=", recs.id()?.to_value()),
        Value::from_vec([
            v!("|"),
            leaf("guest_id", "in", rec_ids_value(guests)?),
            leaf("partner_id", "in", rec_ids_value(partners)?),
        ]),
        leaf("id", "not in", rec_ids_value(new_members)?),
    ])
}
