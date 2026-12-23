//! The broadcast, persona and member management of `discuss.channel`
//! (discuss_channel.py:1586-1672, 1805-1870, 1907-2008): the header
//! broadcasting, the member-for-self lookups, the canonical chat creation,
//! the join shortcut, the group channel and the sub-channel creation.
//!
//! `_add_members` and `_member_indices` are defined in the first part of the
//! Python file (the `discuss_discuss_channel.rs` / `_2` units) and are
//! reached through `recs.call(...)` so their overrides dispatch, exactly like
//! every cross-model call. The `Store(...)` broadcasts are `todo!()` until
//! `mail.tools.discuss::Store` is ported.

use odoo::SqlErrorKind;
use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{
    command_create, db_id, domain_value, id_or_false, rec_ids_value, recs_of_value, ret_records,
    ret_value, striptags,
};

method! {
    /// `_broadcast(self, users)` (discuss_channel.py:1586): broadcast the
    /// current channel header to the given users. ``users`` travels as ids.
    pub async fn _broadcast(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let users_value: Value = p.get("users", Value::Null)?;
        p.done()?;
        let users = recs_of_value(&recs.env().model("res.users"), &users_value);
        for user in users.iter() {
            let channel = recs
                .with_user(db_id(&user.id()?)?)
                .with_context(vals! {"allowed_company_ids": v!([])});
            if channel.has_access("read").await? {
                // Store(bus_channel=user).add(channel, "_store_channel_fields")
                todo!("TODO(port): discuss_channel.py:1593 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)");
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_find_or_create_member_for_self(self)` (discuss_channel.py:1626):
    /// the member record of the current user or guest, joined if needed.
    pub async fn _find_or_create_member_for_self(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let self_member = recs.recs("self_member_id").await?;
        if !self_member.is_empty() {
            return Ok(Ret::Records(self_member));
        }
        let user = recs.env().user();
        let user_is_public = ret_value(
            user.call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?
        .is_truthy();
        if !user_is_public {
            // self._add_members(users=self.env.user)
            return recs
                .call("_add_members", &[], &vals! {"users": rec_ids_value(&user)?})
                .await;
        }
        // guest = self.env["mail.guest"]._get_guest_from_context()
        let guest_model = recs.env().model("mail.guest");
        let guest = match guest_model.call("_get_guest_from_context", &[], &Object::new()).await? {
            Ret::Records(guest) => guest,
            ret => ret_records(ret, &guest_model, "mail.guest._get_guest_from_context")?,
        };
        if !guest.is_empty() {
            // self._add_members(guests=guest)
            return recs
                .call("_add_members", &[], &vals! {"guests": rec_ids_value(&guest)?})
                .await;
        }
        Ok(Ret::Records(recs.env().model("discuss.channel.member")))
    }
}

method! {
    /// `_find_or_create_persona_for_channel(self, guest_name, timezone,
    /// country_code, create_member_params=None, post_joined_message=True)`
    /// (discuss_channel.py:1637): join the current user or create a guest for
    /// the channel. Returns ``(partner, guest)`` — the recordsets travel as
    /// their ids (contract §14).
    pub async fn _find_or_create_persona_for_channel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let guest_name: Value = p.get("guest_name", Value::Null)?;
        let timezone: Value = p.get("timezone", Value::Null)?;
        let country_code: Value = p.get("country_code", Value::Null)?;
        let create_member_params: Value = p.get("create_member_params", Value::Null)?;
        let post_joined_message: bool = p.get("post_joined_message", true)?;
        p.done()?;
        recs.ensure_one()?;
        let mut guest = recs.env().model("mail.guest");
        let member = recs.recs("self_member_id").await?;
        if !member.is_empty() {
            if member.get("invitation_sent_dt").await?.is_truthy() {
                member.set("invitation_sent_dt", Value::Bool(false)).await?;
            }
            let partner = member.recs("partner_id").await?;
            let guest = member.recs("guest_id").await?;
            return Ok(Ret::Value(v!([rec_ids_value(&partner)?, rec_ids_value(&guest)?])));
        }
        let user = recs.env().user();
        let user_is_public = ret_value(
            user.call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?
        .is_truthy();
        if !user_is_public {
            recs.call(
                "_add_members",
                &[],
                &vals! {"users": rec_ids_value(&user)?, "post_joined_message": post_joined_message},
            )
            .await?;
        } else {
            guest = ret_records(
                guest
                    .call(
                        "_get_or_create_guest",
                        &[],
                        &vals! {
                            "guest_name": guest_name.clone(),
                            "country_code": country_code.clone(),
                            "timezone": timezone.clone(),
                        },
                    )
                    .await?,
                &guest,
                "mail.guest._get_or_create_guest",
            )?;
            recs.with_context(vals! {"guest": rec_ids_value(&guest)?})
                .call(
                    "_add_members",
                    &[],
                    &vals! {
                        "guests": rec_ids_value(&guest)?,
                        "create_member_params": create_member_params.clone(),
                        "post_joined_message": post_joined_message,
                    },
                )
                .await?;
        }
        // return (self.env.user.partner_id if not guest else self.env["res.partner"], guest)
        let partner = if guest.is_empty() {
            user.recs("partner_id").await?
        } else {
            recs.env().model("res.partner")
        };
        Ok(Ret::Value(v!([rec_ids_value(&partner)?, rec_ids_value(&guest)?])))
    }
}

method! {
    /// `_get_or_create_chat(self, partners_to)` (discuss_channel.py:1805),
    /// `@api.model`: get the canonical private channel between some partners,
    /// create it if needed. ``partners_to`` is a list of res.partner ids; the
    /// created or found channel is returned.
    pub async fn _get_or_create_chat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partners_to: Value = p.get("partners_to", Value::Null)?;
        p.done()?;
        let user = recs.env().user();
        let user_partner = user.recs("partner_id").await?;
        // partners = (self.env["res.partner"].with_context(active_test=False)
        //             .search([("id", "in", partners_to)]).with_env(self.env)
        //             | self.env.user.partner_id)
        let search_domain = v!([v!(["id", "in", partners_to.clone()])]);
        let partners = recs
            .env()
            .model("res.partner")
            .with_context(vals! {"active_test": false})
            .search(&search_domain, 0, None, None)
            .await?
            .with_env(recs.env().clone())
            .union_one(&user_partner)?;
        if partners.len() > 2 {
            return Err(OdooError::user(
                "A chat should not be created with more than 2 persons. Create a group instead.",
            ));
        }
        let other_partner = partners.difference(&user_partner)?;
        let guests = recs.env().model("mail.guest");
        // Domain("member_indices", "=", self._member_indices(partners, self.env["mail.guest"]))
        //     & Domain("channel_type", "=", "chat")
        let member_indices = ret_value(
            recs.call(
                "_member_indices",
                &[rec_ids_value(&partners)?, rec_ids_value(&guests)?],
                &Object::new(),
            )
            .await?,
            "discuss.channel._member_indices",
        )?;
        let channel_domain = Domain::condition("member_indices", "=", CondValue::from_value(member_indices))
            .and_(Domain::condition("channel_type", "=", CondValue::from_value("chat")));
        // sudo: discuss.channel - a chat of the current user is not readable while its members are gone
        let channel = recs
            .env()
            .model("discuss.channel")
            .with_context(vals! {"active_test": false})
            .sudo(true)
            .search_fetch(&domain_value(&channel_domain), None, 0, None, None)
            .await?;
        // use the same "now" in the whole function to ensure unpin_dt > last_interest_dt
        let now = odoo_orm::fields_temporal::datetime_now();
        let last_interest_dt = Value::Datetime(now - chrono::Duration::seconds(1));
        let self_data = vals! {
            "last_interest_dt": last_interest_dt.clone(),
            "partner_id": db_id(&user_partner.id()?)?,
            "unpin_dt": false,
        };
        // unpin so the chat does not show up for the correspondent until a message has been sent
        let other_data = vals! {
            "last_interest_dt": last_interest_dt.clone(),
            "partner_id": id_or_false(&other_partner)?,
            "unpin_dt": Value::Datetime(now),
        };
        let mut create_members: Vec<Object> = Vec::new();
        // pin the channel for the current partner, restore the members that are gone
        let self_member = channel.recs("self_member_id").await?;
        if !self_member.is_empty() {
            self_member
                .call("write", &[Value::Object(self_data.clone())], &Object::new())
                .await?;
        } else {
            create_members.push(self_data.clone());
        }
        if !other_partner.is_empty() {
            let member_partners = channel
                .recs("channel_member_ids")
                .await?
                .mapped_recs("partner_id")
                .await?;
            if !member_partners.contains(&other_partner)? {
                create_members.push(other_data.clone());
            }
        }
        if !channel.is_empty() {
            if !channel.get("active").await?.is_truthy() {
                channel.call("action_unarchive", &[], &Object::new()).await?;
            }
            if !create_members.is_empty() {
                let commands: Vec<Value> = create_members
                    .into_iter()
                    .map(command_create)
                    .collect();
                channel.set("channel_member_ids", Value::from_vec(commands)).await?;
            }
            let channel = channel.with_env(recs.env().clone());
            channel
                .call("_broadcast", &[rec_ids_value(&user)?], &Object::new())
                .await?;
            return Ok(Ret::Records(channel));
        }
        let created = match recs
            .call(
                "create",
                &[v!({
                    "channel_member_ids": Value::from_vec(
                        create_members.iter().cloned().map(command_create).collect::<Vec<_>>(),
                    ),
                    "channel_type": "chat",
                    "last_interest_dt": last_interest_dt.clone(),
                    "name": partners.mapped("name").await?.iter().map(Value::to_string).collect::<Vec<_>>().join(", "),
                })],
                &Object::new(),
            )
            .await
        {
            Ok(ret) => ret_records(ret, recs, "discuss.channel.create")?,
            // except psycopg2.errors.UniqueViolation: the chat was created
            // concurrently, let the request be retried to join the chat
            // instead (the `from e` cause chain is not carried)
            Err(OdooError::Sql(sql_error)) if sql_error.kind == SqlErrorKind::UniqueViolation => {
                return Err(OdooError::concurrency("chat created concurrently"));
            }
            Err(err) => return Err(err),
        };
        created
            .call(
                "_broadcast",
                &[rec_ids_value(
                    &partners
                        .with_context(vals! {"active_test": true})
                        .mapped_recs("user_ids")
                        .await?,
                )?],
                &Object::new(),
            )
            .await?;
        Ok(Ret::Records(created))
    }
}

method! {
    /// `channel_join(self)` (discuss_channel.py:1907): shortcut to add the
    /// current user as member of self channels; if the user is already a
    /// member, updates the last_interest_dt.
    pub async fn channel_join(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let self_member = recs.recs("self_member_id").await?;
        self_member
            .set("last_interest_dt", Value::Datetime(odoo_orm::fields_temporal::datetime_now()))
            .await?;
        // (self - self.self_member_id.channel_id)._add_members(users=self.env.user)
        let member_channels = self_member.recs("channel_id").await?;
        let others = recs.difference(&member_channels)?;
        others
            .call(
                "_add_members",
                &[],
                &vals! {"users": rec_ids_value(&recs.env().user())?},
            )
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_create_group(self, users_to, default_display_mode=False, name='')`
    /// (discuss_channel.py:1939), `@api.model`: create a group channel and
    /// broadcast it. ``users_to`` is a res.users recordset (traveling as
    /// ids); the created channel is returned.
    pub async fn _create_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let users_to_value: Value = p.get("users_to", Value::Null)?;
        let default_display_mode: Value = p.get("default_display_mode", Value::Bool(false))?;
        let name: Value = p.get("name", v!(""))?;
        p.done()?;
        let users_to = recs_of_value(&recs.env().model("res.users"), &users_to_value);
        let partners = users_to.mapped_recs("partner_id").await?;
        let user = recs.env().user();
        let user_partner = user.recs("partner_id").await?;
        let user_is_public = ret_value(
            user.call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?
        .is_truthy();
        let mut member_commands: Vec<Value> = Vec::new();
        for partner in partners.iter() {
            // "owner" if partner == self.env.user.partner_id and not public, else None
            let channel_role = if partner == user_partner && !user_is_public {
                v!("owner")
            } else {
                Value::Null
            };
            member_commands.push(command_create(vals! {
                "partner_id": db_id(&partner.id()?)?,
                "channel_role": channel_role,
            }));
        }
        let channel = ret_records(
            recs.call(
                "create",
                &[v!({
                    "channel_member_ids": Value::from_vec(member_commands),
                    "channel_type": "group",
                    "default_display_mode": default_display_mode,
                    "name": name,
                })],
                &Object::new(),
            )
            .await?,
            recs,
            "discuss.channel.create",
        )?;
        channel
            .call("_broadcast", &[rec_ids_value(&users_to)?], &Object::new())
            .await?;
        Ok(Ret::Records(channel))
    }
}

method! {
    /// `_create_sub_channel(self, from_message_id=None, name=None)`
    /// (discuss_channel.py:1970): create a sub channel (thread) from a
    /// message of the channel and add the current user and the message
    /// author as members.
    pub async fn _create_sub_channel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let from_message_id: Value = p.get("from_message_id", Value::Null)?;
        let mut name: Value = p.get("name", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let message_model = recs.env().model("mail.message");
        let mut message = message_model.clone();
        if from_message_id.is_truthy() {
            let search_domain = v!([v!(["id", "=", from_message_id.clone()])]);
            message = ret_records(
                message_model.call("search", &[search_domain], &Object::new()).await?,
                &message_model,
                "mail.message.search",
            )?;
        }
        if !name.is_truthy() {
            name = v!("New Thread"); // self.env._("New Thread")
            if !message.is_empty() {
                if ret_value(
                    message.call("_filter_empty", &[], &Object::new()).await?,
                    "mail.message._filter_empty",
                )?
                .is_truthy()
                {
                    name = v!("This message has been removed");
                } else {
                    // elif stripped := message.body and message.body.striptags()
                    let body = message.get("body").await?;
                    if body.is_truthy() {
                        let stripped = striptags(&body.to_string());
                        if !stripped.is_empty() {
                            name = Value::from(stripped.chars().take(30).collect::<String>());
                        }
                    }
                }
            }
        }
        let sub_channel = ret_records(
            recs.call(
                "create",
                &[v!({
                    "channel_type": recs.get("channel_type").await?,
                    "from_message_id": id_or_false(&message)?,
                    "name": name.clone(),
                    "parent_channel_id": db_id(&recs.id()?)?,
                })],
                &Object::new(),
            )
            .await?,
            recs,
            "discuss.channel.create",
        )?;
        sub_channel
            .call(
                "_add_members",
                &[],
                &vals! {
                    "users": rec_ids_value(&recs.env().user())?,
                    "partners": rec_ids_value(&message.recs("author_id").await?)?,
                    "post_joined_message": false,
                },
            )
            .await?;
        if !message.is_empty() {
            // Store(bus_channel=self).add(message, "_store_message_fields").add(
            //     message,
            //     lambda res: res.one("linkedSubChannel",
            //         ["last_interest_dt", "name", "parent_channel_id"], value=sub_channel),
            // )
            todo!("TODO(port): discuss_channel.py:1996 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)");
        }
        let notification = format!(
            "<div class=\"o_mail_notification\" data-oe-type=\"thread_creation\" data-oe-id=\"{}\"></div>",
            db_id(&sub_channel.id()?)?,
        );
        recs.call(
            "message_post",
            &[],
            &vals! {
                "body": Value::Str(notification),
                "body_is_html": true, // the Markup body travels as pre-rendered HTML
                "message_type": "notification",
                "subtype_xmlid": "mail.mt_comment",
            },
        )
        .await?;
        Ok(Ret::Records(sub_channel))
    }
}
