//! The CRUD side of `discuss.channel` (`discuss_channel.py:518-845`): the
//! channel creation with its membership commands, `action_reset_invitation_uuid`,
//! the builtin channels of the module install, `write` with its access checks,
//! the Store sync hook, the deferred `last_interest_dt` bookkeeping and its cron.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::shared::{BYPASS_CREATE_CHECK, is_operational_error, rec_ids_value, ret_value};

method! {
    /// `_get_allowed_channel_member_create_params(self)` — `@api.model`
    /// (discuss_channel.py:519).
    pub async fn _get_allowed_channel_member_create_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(["channel_role", "partner_id", "guest_id", "unpin_dt", "last_interest_dt"])))
    }
}

method! {
    /// `create(self, vals_list)` — `@api.model_create_multi`
    /// (discuss_channel.py:523).
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_list = vals_list_value
            .as_slice()
            .ok_or_else(|| OdooError::internal("create expects a list of dicts"))?
            .to_vec();
        let user_partner_id = recs.env().user().recs("partner_id").await?.id()?;
        let is_public = ret_value(
            recs.env().user().call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?
        .is_truthy();

        let mut new_vals_list: Vec<Value> = Vec::new();
        for vals_value in &vals_list {
            let mut vals = Object::from_value(vals_value)?;
            // find partners to add from partner_ids
            let partner_ids_cmd =
                vals.get("channel_partner_ids").cloned().filter(Value::is_truthy).unwrap_or(Value::Array(Vec::new()));
            let commands = partner_ids_cmd.as_slice().unwrap_or_default().to_vec();
            if commands.iter().any(|cmd| !matches!(cmd.as_slice().and_then(|parts| parts.first()).and_then(Value::as_i64), Some(4 | 6))) {
                return Err(OdooError::validation(
                    "Invalid value when creating a channel with members, only 4 or 6 are allowed.",
                ));
            }
            let mut partner_ids: Vec<Value> = Vec::new();
            for cmd in &commands {
                let parts = cmd.as_slice().unwrap_or_default();
                match parts.first().and_then(Value::as_i64) {
                    Some(4) => {
                        if let Some(id) = parts.get(1) {
                            partner_ids.push(id.clone());
                        }
                    }
                    Some(6) => {
                        if let Some(ids) = parts.get(2) {
                            partner_ids.extend(ids.as_slice().unwrap_or_default().iter().cloned());
                        }
                    }
                    _ => {}
                }
            }

            // find partners to add from channel_member_ids
            let membership_ids_cmd =
                vals.get("channel_member_ids").cloned().unwrap_or(Value::Array(Vec::new()));
            let mut membership_pids: Vec<Value> = Vec::new();
            for cmd in membership_ids_cmd.as_slice().unwrap_or_default() {
                let parts = cmd.as_slice().unwrap_or_default();
                if parts.first().and_then(Value::as_i64) != Some(0) {
                    return Err(OdooError::validation(
                        "Invalid value when creating a channel with memberships, only 0 is allowed.",
                    ));
                }
                let member_vals = parts
                    .get(2)
                    .and_then(Value::as_object)
                    .ok_or_else(|| OdooError::internal("the membership command should carry its values"))?;
                for field_name in member_vals.keys() {
                    let allowed = ret_value(
                        recs.call("_get_allowed_channel_member_create_params", &[], &Object::new()).await?,
                        "_get_allowed_channel_member_create_params",
                    )?;
                    if !allowed.as_slice().unwrap_or_default().iter().any(|name| name.as_str() == Some(field_name)) {
                        return Err(OdooError::validation(format!(
                            "Invalid field “{field_name}” when creating a channel with members.",
                        )));
                    }
                }
                if let Some(pid) = member_vals.get("partner_id") {
                    membership_pids.push(pid.clone());
                }
            }

            let mut partner_ids_to_add = partner_ids.clone();
            // always add current user to new channel to have right values for
            // is_pinned + ensure they have rights to see channel
            if !recs.env().context().get("install_mode").is_some_and(Value::is_truthy) && !is_public {
                let mut unique = partner_ids.clone();
                unique.push(Value::Int(user_partner_id.as_i64().unwrap_or_default()));
                // Python: `list(set(...))` — the port keeps the first-seen order
                let mut seen: Vec<Value> = Vec::new();
                partner_ids_to_add = unique
                    .into_iter()
                    .filter(|id| {
                        if seen.iter().any(|seen| seen.py_eq(id)) {
                            false
                        } else {
                            seen.push(id.clone());
                            true
                        }
                    })
                    .collect();
            }
            let channel_type = vals.get("channel_type").cloned().unwrap_or(v!("channel"));
            let mut member_commands = membership_ids_cmd.as_slice().unwrap_or_default().to_vec();
            for pid in &partner_ids_to_add {
                if membership_pids.iter().any(|membership_pid| membership_pid.py_eq(pid)) {
                    continue;
                }
                let channel_role = if matches!(channel_type.as_str(), Some("channel") | Some("group"))
                    && pid.py_eq(&Value::Int(user_partner_id.as_i64().unwrap_or_default()))
                    && !is_public
                {
                    v!("owner")
                } else {
                    null
                };
                member_commands.push(Value::from_vec([
                    v!(0),
                    v!(0),
                    v!({"partner_id": pid.clone(), "channel_role": channel_role}),
                ]));
            }
            vals.insert("channel_member_ids".to_string(), Value::from_vec(member_commands));

            // clean vals
            vals.shift_remove("channel_partner_ids");
            new_vals_list.push(Value::Object(vals));
        }

        // Create channel and alias
        let recs = recs.with_context(vals! {
            "mail_create_bypass_create_check": BYPASS_CREATE_CHECK,
            "mail_create_nolog": v!(true),
            "mail_create_nosubscribe": v!(true),
        });
        let new_args = [Value::from_vec(new_vals_list)];
        let channels = match cx.call_super(&recs, &new_args, kwargs).await? {
            Ret::Records(channels) => channels,
            _ => return Err(OdooError::internal("discuss.channel.create did not return records")),
        };
        // pop the mail_create_bypass_create_check key to avoid leaking it
        // outside of create)
        let channels = channels.with_context(vals! {"mail_create_bypass_create_check": null});
        channels.call("_subscribe_users_automatically", &[], &Object::new()).await?;
        if !recs.env().context().get("install_mode").is_some_and(Value::is_truthy) && !is_public {
            // Python: `Store(bus_channel=self.env.user).add(channels,
            //             "_store_channel_fields")` — `mail.tools.discuss.Store`
            // has no Rust port yet.
            let _ = rec_ids_value(&channels)?;
            todo!(
                "TODO(port): discuss_channel.py:581 needs mail.tools.discuss::Store \
                 (mail/tools/discuss.py is not ported)"
            )
        }
        Ok(Ret::Records(channels))
    }
}

method! {
    /// `action_reset_invitation_uuid(self)` (discuss_channel.py:584).
    pub async fn action_reset_invitation_uuid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // sudo: discuss.channel.member - anyone can have access to their own role
        let role = recs.recs("self_member_id").await?.sudo(true).get("channel_role").await?;
        if !matches!(role.as_str(), Some("admin") | Some("owner")) {
            return Err(OdooError::access(
                "Only channel owners or administrators can reset the invite link.",
            ));
        }
        let uuid = ret_value(
            recs.call("_generate_random_token", &[], &Object::new()).await?,
            "_generate_random_token",
        )?;
        recs.set("uuid", uuid).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_setup_builtin_channels(self)` — `@api.model`
    /// (discuss_channel.py:592): fill the name / description of the builtin
    /// channels and the body of the module-install notification, in the admin's
    /// language.
    pub async fn _setup_builtin_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let admin = recs
            .env()
            .ref_("base.partner_admin", true)
            .await?
            .ok_or_else(|| OdooError::internal("Missing Record(s): base.partner_admin"))?;
        let admin_lang = admin.get("lang").await?;
        // `translate_env = self.env(context=dict(self.env.context, lang=admin_lang))`
        // — Python only uses it for the `translate_env._(...)` terms; the port
        // writes the English source strings (the translations are data), so the
        // environment itself stays unused.
        let _translate_env = recs.with_context(vals! {"lang": admin_lang});
        let channel_general = recs.env().ref_("mail.channel_all_employees", false).await?;
        if let Some(channel_general) = channel_general {
            if !channel_general.get("name").await?.is_truthy() {
                channel_general
                    .write(vals! {
                        "name": v!("General"),
                        "description": v!("A place to connect and exchange news with colleagues across the company."),
                    })
                    .await?;
            }
        }
        let channel_admin = recs.env().ref_("mail.channel_admin", false).await?;
        if let Some(channel_admin) = channel_admin {
            if !channel_admin.get("name").await?.is_truthy() {
                channel_admin
                    .write(vals! {
                        "name": v!("Administrators"),
                        "description": v!("General channel for administrators."),
                    })
                    .await?;
            }
        }
        let welcome_message = recs.env().ref_("mail.module_install_notification", false).await?;
        if let Some(welcome_message) = welcome_message {
            if !welcome_message.get("body").await?.is_truthy() {
                // Python: `Markup("%s<br/>%s") % (translate_env._(...), translate_env._(...))`
                welcome_message
                    .write(vals! {
                        "body": v!(
                            "Welcome to the #General channel 🎉<br/>This is a space for the whole team to connect and share updates."
                        ),
                    })
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_channel(self)` — `@api.ondelete(at_uninstall=False)`
    /// (discuss_channel.py:617): delete discuss.channel.
    pub async fn _unlink_channel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            channel
                .call(
                    "_bus_send",
                    &[v!("discuss.channel/delete"), v!({"id": channel.id()?.to_value()})],
                    &Object::new(),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `write(self, vals)` (discuss_channel.py:622).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let mut vals = Object::from_value(&vals_value)?;
        if vals.get("name").is_some_and(|name| !name.is_truthy()) {
            // `set(self.mapped("channel_type")) == {"group"}`
            let types: HashSet<String> = recs
                .mapped("channel_type")
                .await?
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect();
            if types == HashSet::from(["group".to_string()]) {
                // Python: `vals = {**vals, "name": ""}`
                vals.insert("name".to_string(), v!(""));
            }
        }
        if let Some(new_channel_type) = vals.get("channel_type") {
            let failing_channels = recs
                .filtered(|channel| {
                    let new_channel_type = new_channel_type.clone();
                    let channel = channel.clone();
                    Box::pin(async move { Ok(channel.get("channel_type").await? != new_channel_type) })
                })
                .await?;
            if !failing_channels.is_empty() {
                let names: Vec<String> = failing_channels
                    .mapped("name")
                    .await?
                    .iter()
                    .map(|name| name.to_string())
                    .collect();
                return Err(OdooError::user(format!(
                    "Cannot change the channel type of: {}",
                    names.join(", ")
                )));
            }
        }
        if let Some(new_is_readonly) = vals.get("is_readonly").cloned() {
            if !recs.env().is_admin().await? {
                let failing_channels = recs
                    .filtered(|channel| {
                        let new_is_readonly = new_is_readonly.clone();
                        let channel = channel.clone();
                        Box::pin(async move {
                            // `channel.is_readonly != vals["is_readonly"] and
                            //  not channel.can_self_edit_readonly_channel`
                            Ok(channel.get("is_readonly").await? != new_is_readonly
                                && !channel.get("can_self_edit_readonly_channel").await?.is_truthy())
                        })
                    })
                    .await?;
                if !failing_channels.is_empty() {
                    return Err(OdooError::user(format!(
                        "You do not have the rights to change the read-only state of: {}.",
                        Value::from_vec(failing_channels.mapped("display_name").await?).py_repr()
                    )));
                }
            }
        }
        if let Some(new_member_indices) = vals.get("member_indices").cloned() {
            let failing_channels = recs
                .filtered(|channel| {
                    let new_member_indices = new_member_indices.clone();
                    let channel = channel.clone();
                    Box::pin(async move {
                        Ok(channel.get("member_indices").await? != new_member_indices)
                    })
                })
                .await?;
            if !failing_channels.is_empty() {
                return Err(OdooError::user(format!(
                    "Cannot change the member combination of: {}",
                    Value::from_vec(failing_channels.mapped("display_name").await?).py_repr()
                )));
            }
        }
        if vals.contains_key("name") || vals.contains_key("description") || vals.contains_key("image_128") {
            if !recs.env().is_admin().await? {
                let failing_channels = recs
                    .filtered(|channel| {
                        let channel = channel.clone();
                        Box::pin(async move {
                            // `channel.is_readonly and not
                            //  channel.can_self_edit_readonly_channel`
                            Ok(channel.get("is_readonly").await?.is_truthy()
                                && !channel.get("can_self_edit_readonly_channel").await?.is_truthy())
                        })
                    })
                    .await?;
                if !failing_channels.is_empty() {
                    return Err(OdooError::user(format!(
                        "You do not have the rights to change the name, description or avatar as a regular member of these read-only channels: {}.",
                        Value::from_vec(failing_channels.mapped("display_name").await?).py_repr()
                    )));
                }
            }
        }
        if vals.contains_key("from_message_id") || vals.contains_key("parent_channel_id") {
            let names: Vec<String> = recs.mapped("name").await?.iter().map(|name| name.to_string()).collect();
            return Err(OdooError::user(format!(
                "Cannot change initial message nor parent channel of: {}.",
                Value::from_vec(names).py_repr()
            )));
        }
        if vals.contains_key("group_public_id") {
            let failing_channels = recs
                .filtered(|channel| {
                    let channel = channel.clone();
                    Box::pin(async move { Ok(channel.get("parent_channel_id").await?.is_truthy()) })
                })
                .await?;
            if !failing_channels.is_empty() {
                return Err(OdooError::user(format!(
                    "Cannot change authorized group of sub-channel: {}.",
                    Value::from_vec(failing_channels.mapped("name").await?).py_repr()
                )));
            }
        }
        if let Some(new_active) = vals.get("active").cloned() {
            let channels_to_check = recs
                .filtered(|channel| {
                    let new_active = new_active.clone();
                    let channel = channel.clone();
                    Box::pin(async move { Ok(channel.get("active").await? != new_active) })
                })
                .await?;
            if !channels_to_check.is_empty() {
                let is_system = ret_value(
                    recs.env().user().call("has_group", &[v!("base.group_system")], &Object::new()).await?,
                    "res.users.has_group",
                )?
                .is_truthy();
                let failing_channels = channels_to_check
                    .filtered(|channel| {
                        let channel = channel.clone();
                        Box::pin(async move {
                            let channel_type = channel.get("channel_type").await?;
                            let is_channel_or_group =
                                matches!(channel_type.as_str(), Some("channel") | Some("group"));
                            if !is_channel_or_group || is_system {
                                return Ok(false);
                            }
                            // sudo: discuss.channel.member - allow reading
                            // channel_role for access checks
                            Ok(channel
                                .recs("self_member_id")
                                .await?
                                .sudo(true)
                                .get("channel_role")
                                .await?
                                .as_str()
                                != Some("owner"))
                        })
                    })
                    .await?;
                if !failing_channels.is_empty() {
                    let names: Vec<String> = failing_channels
                        .mapped("name")
                        .await?
                        .iter()
                        .map(|name| name.to_string())
                        .collect();
                    return Err(OdooError::user(format!(
                        "Cannot change the active state of the following channels: {}. \
                         You must be the owner or a system administrator to change it.",
                        names.join(", ")
                    )));
                }
            }
        }
        if let Some(new_display_mode) = vals.get("default_display_mode").cloned() {
            let is_admin = ret_value(
                recs.env().user().call("_is_admin", &[], &Object::new()).await?,
                "res.users._is_admin",
            )?
            .is_truthy();
            if !is_admin
                && !recs
                    .filtered(|channel| {
                        let new_display_mode = new_display_mode.clone();
                        let channel = channel.clone();
                        Box::pin(async move {
                            if channel.get("default_display_mode").await? == new_display_mode {
                                return Ok(false);
                            }
                            // sudo: discuss.channel.member - allow reading
                            // channel_role for access checks
                            Ok(!matches!(
                                channel.recs("self_member_id").await?.sudo(true).get("channel_role").await?.as_str(),
                                Some("owner") | Some("admin")
                            ))
                        })
                    })
                    .await?
                    .is_empty()
            {
                return Err(OdooError::access(
                    "Only the channel owner or database admins can convert a meeting to a chat.",
                ));
            }
        }
        let new_args = [Value::Object(vals.clone())];
        let result = cx.call_super(recs, &new_args, kwargs).await?;
        if vals.get("group_ids").is_some_and(Value::is_truthy) {
            recs.call("_subscribe_users_automatically", &[], &Object::new()).await?;
        }
        Ok(result)
    }
}

method! {
    /// `_sync_field_names(self, res)` (discuss_channel.py:724) — the Store sync
    /// hook of `bus.sync.mixin`: keys are bus subchannel names, values are
    /// lists of field names to sync.
    ///
    /// `mail.tools.discuss.Store` has no Rust port yet, so the whole body is a
    /// gap: the super call reaches `bus.sync.mixin._sync_field_names` (another
    /// unit) and the `res[None].attr(...)` / `res[None].extend(...)` updates of
    /// this class stay behind it.
    pub async fn _sync_field_names(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = &cx;
        todo!(
            "TODO(port): discuss_channel.py:724 uses bus.sync.mixin._sync_field_names \
             (unit mail-mdl-res_role) and mail.tools.discuss::Store (not ported)"
        )
    }
}

method! {
    /// `_update_last_interest_dt(self, date=None)` (discuss_channel.py:738):
    /// update last_interest_dt while avoiding concurrency errors between
    /// parallel posters.
    ///
    /// Updating it to a recent value is important to unhide (if necessary) and
    /// to bump the channel to the top of the list when new messages are posted.
    ///
    /// Writing the channel row directly would lock it for the rest of the
    /// (possibly slow, e.g. AI flow) request transaction, so parallel posts on
    /// a busy channel pile up on that lock and crash with a Postgres
    /// serialization error (could not serialize access due to concurrent
    /// update). Instead the new value is appended to
    /// ``discuss.channel.last.interest.update`` (an INSERT never serializes
    /// against parallel posters and commits atomically with the message) and
    /// synced onto the channel after commit by ``_sync_last_interest_dt``. The
    /// ``ir_cron_discuss_channel_sync_last_interest_dt`` cron is triggered up
    /// front, committing with the rows as a durable safety net, and the
    /// post-commit sync cancels it once the rows are drained; if that sync
    /// never runs or fails, the cron drains them. Tests and module
    /// install/upgrade keep writing synchronously (see below). Reads and
    /// sorting keep using the indexed channel column.
    pub async fn _update_last_interest_dt(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date_arg: Option<Value> = p.opt("date")?;
        p.done()?;
        let date = match date_arg {
            Some(date) if date.is_truthy() => date,
            _ => Value::Datetime(odoo_orm::fields_temporal::datetime_now()),
        };
        // Postcommit hooks are skipped by TestCursor.commit() in tests, and the
        // separate transaction below is unsafe while the registry is still
        // loading (module install/upgrade); in both cases nothing drains the
        // queue, so write synchronously to avoid stale reads.
        if odoo::config::config().test_enable || !recs.env().registry().ready {
            // sudo: discuss.channel - can update last interest in controlled flows
            recs.sudo(true).set("last_interest_dt", date).await?;
            return Ok(Ret::None);
        }
        // sudo: discuss.channel.last.interest.update - internal bookkeeping in
        // controlled flows
        let mut to_create: Vec<Object> = Vec::new();
        for channel in recs.iter() {
            to_create.push(vals! {
                "channel_id": channel.id()?.to_value(),
                "last_interest_dt": date.clone(),
            });
        }
        recs.env()
            .model("discuss.channel.last.interest.update")
            .sudo(true)
            .create(to_create)
            .await?;
        let cr = recs.env().cr();
        let callbacks = cr.postcommit.clone();
        if cr.postcommit.data_get("mail.sync_last_interest_dt").is_none() {
            cr.postcommit.data_set("mail.sync_last_interest_dt", Value::Array(Vec::new()));
            let dbname = cr.dbname().to_string();
            // sudo: ir.cron - the poster may be a public/guest visitor with no
            // access to the cron.
            let trigger = recs
                .env()
                .ref_("mail.ir_cron_discuss_channel_sync_last_interest_dt", true)
                .await?
                .ok_or_else(|| OdooError::internal("Missing Record(s): mail.ir_cron_discuss_channel_sync_last_interest_dt"))?
                .sudo(true);
            let trigger_id = trigger.id()?.as_i64().unwrap_or_default();
            trigger
                .call(
                    "_trigger",
                    &[],
                    &vals! {"at": Value::Datetime(odoo_orm::fields_temporal::datetime_now() + chrono::Duration::minutes(1))},
                )
                .await?;
            // `@cr.postcommit.add def sync_last_interest_dt(): ...` — a fresh
            // transaction (hence a fresh snapshot) so the channel UPDATE does
            // not conflict with writes committed during the request, applying
            // the update within a second and dropping the trigger so the cron
            // never fires. If every channel drained, cancel the trigger; if
            // some were locked (or the sync raised) the committed trigger stays
            // and the cron drains the leftover rows a minute later.
            // SUPERUSER_ID: the request user is gone in this detached
            // transaction, and the poster may be a public/guest visitor with no
            // write access to the channel, so the sync must run as superuser
            // (same as the cron, which runs as root).
            cr.postcommit.add(move || {
                let dbname = dbname.clone();
                let callbacks = callbacks.clone();
                Box::pin(async move {
                    let sync = (|| async {
                        let registry = Registry::get_or_new(&dbname)?;
                        let new_cr = registry.cursor(false).await?;
                        let env = Environment::new(new_cr, odoo::init::SUPERUSER_ID, Object::new(), true, Arc::clone(&registry))?;
                        let channel_ids: Vec<Value> = callbacks
                            .data_get("mail.sync_last_interest_dt")
                            .unwrap_or(Value::Array(Vec::new()))
                            .as_slice()
                            .unwrap_or_default()
                            .to_vec();
                        let synced = ret_value(
                            env.model("discuss.channel")
                                .call("_sync_last_interest_dt", &[Value::from_vec(channel_ids.clone())], &Object::new())
                                .await?,
                            "discuss.channel._sync_last_interest_dt",
                        )?;
                        if synced.as_slice().map(|items| items.len()).unwrap_or_default() == channel_ids.len() {
                            // Python: `with tools.mute_logger('odoo.models.unlink'):`
                            let _mute = odoo_tools::misc::mute_logger(&["odoo.models.unlink"]);
                            env.model("ir.cron.trigger")
                                .browse(vec![Id::Db(trigger_id)])
                                .unlink()
                                .await?;
                        }
                        Ok(())
                    })();
                    // Python: `except psycopg2.OperationalError: pass` —
                    // transient (serialization/lock/connection): leave the
                    // trigger so the cron drains the durable rows
                    match sync.await {
                        Ok(()) => Ok(()),
                        Err(err) if is_operational_error(&err) => Ok(()),
                        Err(err) => Err(err),
                    }
                })
            });
        }
        // `channel_ids.update(self.ids)`
        let ids = recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>();
        cr.postcommit.data_mut(|data| {
            let entry = data
                .entry("mail.sync_last_interest_dt".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(items) = entry.as_array_mut() {
                for id in ids {
                    if !items.contains(&id) {
                        items.push(id);
                    }
                }
            }
        });
        Ok(Ret::None)
    }
}

method! {
    /// `_sync_last_interest_dt(self, channel_ids)` (discuss_channel.py:798):
    /// apply the appended ``last_interest_dt`` updates onto the given channel
    /// rows.
    ///
    /// Meant to run in a privileged background transaction (the post-commit
    /// hook builds a superuser environment, the cron runs as root), hence with
    /// a fresh snapshot, so the channel UPDATE does not conflict with writes
    /// committed during the original request. Channel rows are locked with
    /// ``try_lock_for_update`` (``FOR NO KEY UPDATE SKIP LOCKED``, allowed
    /// since ``last_interest_dt`` is not an identifier): a row held by a
    /// concurrent syncer or a direct writer is skipped so we neither block nor
    /// delete its pending rows. Rows inserted after the read also stay queued.
    ///
    /// Returns the channels whose updates were applied (the lockable subset),
    /// letting the caller tell genuine batch overflow from rows left behind by
    /// locks and decide whether/when to retrigger the cron to drain what
    /// remains.
    pub async fn _sync_last_interest_dt(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channel_ids: Value = p.get("channel_ids", Value::Null)?;
        p.done()?;
        let last_interest_update = recs.env().model("discuss.channel.last.interest.update");
        let channel_ids: Vec<Id> = channel_ids
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|id| id.as_i64().map(Id::Db))
            .collect();
        let channels = recs.browse(channel_ids);
        let lockable = channels.try_lock_for_update(true, None).await?;
        let pending = last_interest_update
            .search_fetch(
                &Value::from_vec([Value::from_vec([
                    v!("channel_id"),
                    v!("in"),
                    rec_ids_value(&lockable)?,
                ])]),
                None,
                0,
                None,
                None,
            )
            .await?;
        let mut max_by_channel_id: HashMap<i64, Value> = HashMap::new();
        for update in pending.iter() {
            let channel_id = update.recs("channel_id").await?.id()?;
            let last_interest_dt = update.get("last_interest_dt").await?;
            let channel_id_i64 = channel_id.as_i64().unwrap_or_default();
            match max_by_channel_id.get(&channel_id_i64) {
                // `max_by_channel_id[channel_id] < update.last_interest_dt`
                Some(previous) if previous.py_cmp(&last_interest_dt) != Some(std::cmp::Ordering::Less) => {}
                _ => {
                    max_by_channel_id.insert(channel_id_i64, last_interest_dt);
                }
            }
        }
        for channel in lockable.iter() {
            let max_dt = match channel.id() {
                Ok(Id::Db(id)) => max_by_channel_id.get(&id).cloned(),
                _ => None,
            };
            let Some(max_dt) = max_dt else { continue };
            // `if max_dt and (not channel.last_interest_dt or
            //                 channel.last_interest_dt < max_dt)`
            let current = channel.get("last_interest_dt").await?;
            if max_dt.is_truthy() && (!current.is_truthy() || current.py_cmp(&max_dt) == Some(std::cmp::Ordering::Less)) {
                channel.set("last_interest_dt", max_dt).await?;
            }
        }
        // Python: `with tools.mute_logger('odoo.models.unlink'):`
        let _mute = odoo_tools::misc::mute_logger(&["odoo.models.unlink"]);
        pending.unlink().await?;
        Ok(Ret::Value(rec_ids_value(&lockable)?))
    }
}

method! {
    /// `_cron_sync_last_interest_dt(self, batch_size=1000)`
    /// (discuss_channel.py:829): drain pending appended ``last_interest_dt``
    /// updates (durable fallback for the post-commit sync; also recovers
    /// updates whose worker died before the post-commit hook ran).
    pub async fn _cron_sync_last_interest_dt(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_size: i64 = p.get("batch_size", 1000)?;
        p.done()?;
        let last_interest_update = recs.env().model("discuss.channel.last.interest.update");
        let cron = recs
            .env()
            .ref_("mail.ir_cron_discuss_channel_sync_last_interest_dt", true)
            .await?
            .ok_or_else(|| OdooError::internal("Missing Record(s): mail.ir_cron_discuss_channel_sync_last_interest_dt"))?;
        let channel_ids = last_interest_update
            .search_fetch(&Value::Array(Vec::new()), None, 0, Some(batch_size), None)
            .await?
            .recs("channel_id")
            .await?;
        if channel_ids.is_empty() {
            return Ok(Ret::None);
        }
        let synced = ret_value(
            recs.call("_sync_last_interest_dt", &[rec_ids_value(&channel_ids)?], &Object::new()).await?,
            "_sync_last_interest_dt",
        )?;
        let synced_ids: HashSet<i64> = synced
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_i64)
            .collect();
        // `locked_ids = list(set(channel_ids) - set(synced.ids))`
        let locked_ids: Vec<i64> = channel_ids
            .int_ids()?
            .into_iter()
            .filter(|id| !synced_ids.contains(id))
            .collect();
        let drainable = last_interest_update.search_count(
            &Value::from_vec([Value::from_vec([
                v!("channel_id"),
                v!("not in"),
                Value::from_vec(locked_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()),
            ])]),
            Some(1),
        )
        .await?;
        if !synced.is_empty() && drainable != 0 {
            // progress made and a reachable row remains: drain it right away
            cron.call("_trigger", &[], &Object::new()).await?;
        } else if !locked_ids.is_empty() || drainable != 0 {
            // only locked channels left, or no progress this run: retry after a
            // delay to let locks release
            cron.call(
                "_trigger",
                &[],
                &vals! {"at": Value::Datetime(odoo_orm::fields_temporal::datetime_now() + chrono::Duration::minutes(1))},
            )
            .await?;
        }
        Ok(Ret::None)
    }
}
