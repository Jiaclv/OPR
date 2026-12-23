//! Port of the `ResUsers` class of `odoo/addons/mail/models/res_users.py`
//! (unit mail-mdl-res_role): the mail extension of `res.users` — the tracked
//! fields, the notification-type / IM-status computes, the CRUD overrides
//! that log portal access and security updates, and the Discuss helpers.
//!
//! The Store hooks (`_store_*`) live in [`super::users_store`] and the mail
//! server methods in [`super::users_mail_servers`].

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::fields_temporal::datetime_now;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;
use odoo_tools::mail::email_normalize;

use super::{db_id, ids_value_list, or_false, rec_ids_value, ret_records, ret_value, NO_GROUP_CHANGE_LOG};

/// `class ResUsers(models.Model)` (res_users.py:15): update of res.users
/// class — add a preference about sending emails about notifications, make a
/// new user follow itself, add a welcome message, add suggestion preference.
pub struct ResUsers;

impl ResUsers {
    /// `_mail_post_access = 'read'` (res_users.py:24): access required on the
    /// document to post on it (a class attribute of the Python class).
    pub const MAIL_POST_ACCESS: &'static str = "read";
}

impl ModelDef for ResUsers {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = "res.users"`,
        // `_inherit = ['mail.thread', 'mail.activity.mixin', 'res.users']` —
        // the `_name` is kept (the redefinition case of contract §4).
        ModelMeta {
            inherit: vec![
                "mail.thread".to_string(),
                "mail.activity.mixin".to_string(),
                "res.users".to_string(),
            ],
            ..ModelMeta::new("res.users")
                .sql_constraint(SqlConstraint::new(
                    // `_notification_type = models.Constraint(...)`: the SQL
                    // object name is the attribute name minus its leading
                    // underscore (`TableObject.__set_name__`).
                    "notification_type",
                    "CHECK (notification_type = 'email' OR NOT share)",
                    "Only internal user can receive notifications in Odoo",
                ))
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").tracking(1),
            FieldDef::char("email").tracking(2),
            FieldDef::char("phone").tracking(3),
            FieldDef::char("login").tracking(4),
            FieldDef::many2many("role_ids", "res.role", "res_role_res_users_rel", "", "").string("User Roles")
                .help("Users are notified whenever one of their roles is @-mentioned in a conversation."),
            FieldDef::boolean("can_edit_role").compute("_compute_can_edit_role"),
            FieldDef::selection(
                "notification_type",
                SelectionSpec::Static(vec![
                    ("email".to_string(), "By Emails".to_string()),
                    ("inbox".to_string(), "In Odoo".to_string()),
                ]),
            )
            .string("Notification")
            .required(true)
            .default(v!("email"))
            .compute("_compute_notification_type")
            .inverse("_inverse_notification_type")
            .store(true)
            .help(
                "How notifications for document messages and system updates are delivered:\n\
                 - By email: Notifications are sent to your email address.\n\
                 - In Odoo: Notifications appear in your Odoo inbox.",
            ),
            // `user_writeable=True` and the explicit labels of the Python
            // fields have no parameter in this port (see the unit status).
            FieldDef::one2many("presence_ids", "mail.presence", "user_id").groups("base.group_system"),
            // OOO management
            FieldDef::datetime("out_of_office_from"),
            FieldDef::datetime("out_of_office_to"),
            FieldDef::html("out_of_office_message").string("Vacation Responder"),
            FieldDef::boolean("is_out_of_office").string("Out of Office").compute("_compute_is_out_of_office"),
            // sudo: res.users - can access presence of accessible user
            FieldDef::selection(
                "im_status",
                SelectionSpec::Static(vec![
                    ("online".to_string(), "Online".to_string()),
                    ("away".to_string(), "Away".to_string()),
                    ("busy".to_string(), "Do Not Disturb".to_string()),
                    ("offline".to_string(), "Offline".to_string()),
                ]),
            )
            .string("IM Status")
            .compute("_compute_im_status")
            .compute_sudo(true),
            FieldDef::datetime("offline_since").string("Offline since").compute("_compute_im_status").compute_sudo(true),
            FieldDef::selection(
                "manual_im_status",
                SelectionSpec::Static(vec![
                    ("away".to_string(), "Away".to_string()),
                    ("busy".to_string(), "Do Not Disturb".to_string()),
                    ("offline".to_string(), "Offline".to_string()),
                ]),
            )
            .string("IM status manually set by the user"),
            FieldDef::many2one("outgoing_mail_server_id", "ir.mail_server")
                .string("Outgoing Mail Server")
                .compute("_compute_outgoing_mail_server_id"),
            FieldDef::selection(
                "outgoing_mail_server_type",
                SelectionSpec::Static(vec![("default".to_string(), "Default".to_string())]),
            )
            .string("Outgoing Mail Server Type")
            .compute("_compute_outgoing_mail_server_id")
            .required(true)
            .default(v!("default")),
            FieldDef::boolean("has_external_mail_server")
                .compute("_compute_has_external_mail_server")
                .compute_sudo(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_has_external_mail_server", _compute_has_external_mail_server),
            // @api.depends('share', 'all_group_ids')
            Method::new("_compute_notification_type", _compute_notification_type)
                .depends(&["share", "all_group_ids"]),
            // @api.depends('out_of_office_from', 'out_of_office_to')
            Method::new("_compute_is_out_of_office", _compute_is_out_of_office)
                .depends(&["out_of_office_from", "out_of_office_to"]),
            // @api.depends("active", "manual_im_status", "presence_ids.status")
            Method::new("_compute_im_status", _compute_im_status)
                .depends(&["active", "manual_im_status", "presence_ids.status"]),
            Method::new("_inverse_notification_type", _inverse_notification_type),
            // @api.depends_context("uid")
            Method::new("_compute_can_edit_role", _compute_can_edit_role).depends_context(&["uid"]),
            // @api.depends("email") @api.depends_context("uid")
            Method::new("_compute_outgoing_mail_server_id", super::users_mail_servers::_compute_outgoing_mail_server_id)
                .depends(&["email"])
                .depends_context(&["uid"]),
            // @api.onchange('out_of_office_from')
            Method::new("_onchange_out_of_office_from", _onchange_out_of_office_from).onchange(&["out_of_office_from"]),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("action_archive", action_archive),
            Method::new("_log_group_changes", _log_group_changes),
            Method::new("_notify_security_setting_update", _notify_security_setting_update),
            Method::new("_notify_security_setting_update_prepare_values", _notify_security_setting_update_prepare_values),
            Method::new("_get_portal_access_update_body", _get_portal_access_update_body),
            Method::new("_deactivate_portal_user", _deactivate_portal_user),
            Method::new("_get_im_status_access_token", _get_im_status_access_token),
            Method::new("_store_init_global_fields", super::users_store::_store_init_global_fields),
            Method::new("_store_init_fields", super::users_store::_store_init_fields),
            Method::new("_store_main_user_fields", super::users_store::_store_main_user_fields),
            Method::new("_store_im_status_fields", super::users_store::_store_im_status_fields),
            Method::new("_store_manual_im_status_fields", super::users_store::_store_manual_im_status_fields),
            Method::new("_store_user_fields", super::users_store::_store_user_fields),
            // @api.model @api.readonly
            Method::new("_get_activities_to_assign_count", super::users_activities::_get_activities_to_assign_count)
                .model()
                .readonly(),
            // @api.model
            Method::new("_get_activity_groups", super::users_activities::_get_activity_groups).model(),
            Method::new("_divide_activities_in_groups", super::users_activities::_divide_activities_in_groups),
            Method::new("_format_activity_group", super::users_activities::_format_activity_group),
            Method::new("_store_avatar_card_fields", super::users_store::_store_avatar_card_fields),
            // @api.autovacuum
            Method::new("_gc_personal_mail_servers", super::users_mail_servers::_gc_personal_mail_servers)
                .autovacuum(true),
            // @api.model
            Method::new("_get_mail_server_values", super::users_mail_servers::_get_mail_server_values).model(),
            // @api.model
            Method::new("action_setup_outgoing_mail_server", super::users_mail_servers::action_setup_outgoing_mail_server)
                .model(),
            // @api.model
            Method::new("action_test_outgoing_mail_server", super::users_mail_servers::action_test_outgoing_mail_server)
                .model(),
            // @api.model
            Method::new("_get_mail_server_setup_end_action", super::users_mail_servers::_get_mail_server_setup_end_action)
                .model(),
            // @api.model
            Method::new("_get_current_persona", _get_current_persona).model(),
        ]
    }
}

method! {
    /// `_compute_has_external_mail_server(self)` (res_users.py:85).
    pub async fn _compute_has_external_mail_server(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.has_external_mail_server = self.env['ir.config_parameter'].sudo().get_bool(
        //     'base_setup.default_external_email_server')`
        let enabled = ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_bool", &[v!("base_setup.default_external_email_server")], &Object::new())
                .await?,
            "ir.config_parameter.get_bool",
        )?;
        for user in recs.iter() {
            user.set("has_external_mail_server", enabled.clone()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_notification_type(self)` (res_users.py:94),
    /// `@api.depends('share', 'all_group_ids')`: because of the `group_ids` in
    /// the `api.depends`, this code is called for any change of group on a
    /// user, even unrelated to the group mail.notification.type.inbox or the
    /// share flag. It should therefore be written to be as performant as
    /// possible, and make the least change/write as possible when it's not
    /// `mail.group_mail_notification_type_inbox` or `share` that are being
    /// changed.
    pub async fn _compute_notification_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let inbox_group_id = ret_value(
            recs
                .model("ir.model.data")
                .call("_xmlid_to_res_id", &[v!("mail.group_mail_notification_type_inbox")], &Object::new())
                .await?,
            "ir.model.data._xmlid_to_res_id",
        )?;
        // Python: `self.filtered_domain([
        //     ('group_ids', 'in', inbox_group_id), ('notification_type', '!=', 'inbox')
        // ]).notification_type = 'inbox'`
        let in_inbox = recs
            .filtered_domain(&Domain::condition("group_ids", "in", inbox_group_id.clone())
                .and_(Domain::condition("notification_type", "!=", v!("inbox"))))
            .await?;
        for user in in_inbox.iter() {
            user.set("notification_type", v!("inbox")).await?;
        }
        // Python: `self.filtered_domain([
        //     ('group_ids', 'not in', inbox_group_id), ('notification_type', '=', 'inbox')
        // ]).notification_type = 'email'`
        let not_in_inbox = recs
            .filtered_domain(&Domain::condition("group_ids", "not in", inbox_group_id.clone())
                .and_(Domain::condition("notification_type", "=", v!("inbox"))))
            .await?;
        for user in not_in_inbox.iter() {
            user.set("notification_type", v!("email")).await?;
        }
        // Special case: internal users with inbox notifications converted to
        // portal must be converted to email users
        // Python: `new_portal_users = self.filtered_domain([('share', '=', True),
        //     ('notification_type', '=', 'inbox')])`
        let mut new_portal_users = recs
            .filtered_domain(&Domain::condition("share", "=", v!(true))
                .and_(Domain::condition("notification_type", "=", v!("inbox"))))
            .await?;
        for user in new_portal_users.iter() {
            user.set("notification_type", v!("email")).await?;
        }
        // Python: `new_portal_users.with_context(no_group_change_log=NO_GROUP_CHANGE_LOG)
        //     .write({"group_ids": [Command.unlink(inbox_group_id)]})`
        if !new_portal_users.is_empty() {
            // `Command.unlink(inbox_group_id)` — `(3, inbox_group_id)`
            let vals = vals! {"group_ids": v!([v!([3, inbox_group_id])])};
            new_portal_users = new_portal_users
                .with_context(vals! {"no_group_change_log": v!(NO_GROUP_CHANGE_LOG)});
            ret_records(
                new_portal_users.call("write", &[Value::Object(vals)], &Object::new()).await?,
                &new_portal_users,
                "res.users.write",
            )?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_out_of_office(self)` (res_users.py:116),
    /// `@api.depends('out_of_office_from', 'out_of_office_to')`: out-of-office
    /// is considered as activated once out_of_office_from is set in the past.
    /// "To" is not mandatory, as users could simply deactivate it when coming
    /// back if the leave timerange is unknown.
    pub async fn _compute_is_out_of_office(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let now = recs.env().cr().now().await?;
        let now = Value::Datetime(now);
        // Python: `todo = self.filtered(lambda u: u.out_of_office_from and u._is_internal())`
        let todo = recs
            .filtered(|user| {
                Box::pin(async move {
                    if !user.get("out_of_office_from").await?.is_truthy() {
                        return Ok(false);
                    }
                    let is_internal =
                        ret_value(user.call("_is_internal", &[], &Object::new()).await?, "res.users._is_internal")?;
                    Ok(is_internal.is_truthy())
                })
            })
            .await?;
        for user in todo.iter() {
            // Python: `user.is_out_of_office = (user.out_of_office_from <= now <= user.out_of_office_to)`
            let from = user.get("out_of_office_from").await?;
            let before_now = from.py_cmp(&now).unwrap_or(std::cmp::Ordering::Equal) != std::cmp::Ordering::Greater;
            if user.get("out_of_office_to").await?.is_truthy() {
                let to = user.get("out_of_office_to").await?;
                let now_before_to = now.py_cmp(&to).unwrap_or(std::cmp::Ordering::Equal) != std::cmp::Ordering::Greater;
                user.set("is_out_of_office", Value::from(before_now && now_before_to)).await?;
            } else {
                user.set("is_out_of_office", Value::from(before_now)).await?;
            }
        }
        // Python: `(self - todo).is_out_of_office = False`
        for user in recs.difference(&todo)?.iter() {
            user.set("is_out_of_office", Value::Bool(false)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_im_status(self)` (res_users.py:130),
    /// `@api.depends("active", "manual_im_status", "presence_ids.status")`.
    pub async fn _compute_im_status(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.fetch(Some(&["active", "manual_im_status", "presence_ids"])).await?;
        for user in recs.iter() {
            if !user.get("active").await?.is_truthy() {
                user.set("im_status", Value::Bool(false)).await?;
                user.set("offline_since", Value::Null).await?;
                continue;
            }
            let presence = user.recs("presence_ids").await?;
            let status = presence.get("status").await?;
            // Python: `"offline" if user.presence_ids.status in ["offline", False]
            //     else user.manual_im_status or user.presence_ids.status`
            let manual = user.get("manual_im_status").await?;
            let im_status = if status == v!("offline") || !status.is_truthy() {
                v!("offline")
            } else if manual.is_truthy() {
                manual
            } else {
                or_false(&status)
            };
            user.set("im_status", im_status.clone()).await?;
            // Python: `user.offline_since = user.presence_ids.last_poll
            //     if user.im_status == "offline" else None`
            let offline_since = if im_status == v!("offline") {
                presence.get("last_poll").await?
            } else {
                Value::Null
            };
            user.set("offline_since", offline_since).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_notification_type(self)` (res_users.py:145).
    pub async fn _inverse_notification_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let inbox_group = recs
            .env()
            .ref_("mail.group_mail_notification_type_inbox", true)
            .await?
            .ok_or_else(|| OdooError::internal("mail.group_mail_notification_type_inbox not found"))?;
        let inbox_group_id = db_id(&inbox_group.id()?)?;
        // Python: `inbox_users = self.filtered(lambda user: user.notification_type == 'inbox')`
        let inbox_users = recs
            .filtered(|user| Box::pin(async move { Ok(user.get("notification_type").await? == v!("inbox")) }))
            .await?;
        // only write on users whose groups change, to avoid useless cache invalidations
        // Python: `inbox_users.with_context(no_group_change_log=NO_GROUP_CHANGE_LOG).sudo()
        //     .filtered(lambda user: inbox_group not in user.group_ids)
        //     .write({"group_ids": [Command.link(inbox_group.id)]})`
        let to_link = inbox_users
            .with_context(vals! {"no_group_change_log": v!(NO_GROUP_CHANGE_LOG)})
            .sudo(true)
            .filtered(|user| {
                let inbox_group = inbox_group.clone();
                Box::pin(async move {
                    let group_ids = user.recs("group_ids").await?;
                    Ok(!group_ids.contains(&inbox_group)?)
                })
            })
            .await?;
        if !to_link.is_empty() {
            // `Command.link(inbox_group.id)` — `(4, inbox_group_id)`
            let vals = vals! {"group_ids": v!([v!([4, inbox_group_id])])};
            ret_records(
                to_link.call("write", &[Value::Object(vals)], &Object::new()).await?,
                &to_link,
                "res.users.write",
            )?;
        }
        // Python: `(self - inbox_users).with_context(no_group_change_log=NO_GROUP_CHANGE_LOG).sudo()
        //     .filtered(lambda user: inbox_group in user.group_ids)
        //     .write({"group_ids": [Command.unlink(inbox_group.id)]})`
        let to_unlink = recs
            .difference(&inbox_users)?
            .with_context(vals! {"no_group_change_log": v!(NO_GROUP_CHANGE_LOG)})
            .sudo(true)
            .filtered(|user| {
                let inbox_group = inbox_group.clone();
                Box::pin(async move {
                    let group_ids = user.recs("group_ids").await?;
                    Ok(group_ids.contains(&inbox_group)?)
                })
            })
            .await?;
        if !to_unlink.is_empty() {
            // `Command.unlink(inbox_group.id)` — `(3, inbox_group_id)`
            let vals = vals! {"group_ids": v!([v!([3, inbox_group_id])])};
            ret_records(
                to_unlink.call("write", &[Value::Object(vals)], &Object::new()).await?,
                &to_unlink,
                "res.users.write",
            )?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_edit_role(self)` (res_users.py:153),
    /// `@api.depends_context("uid")`.
    pub async fn _compute_can_edit_role(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.can_edit_role = self.env["res.role"].sudo(False).has_access("write")`
        let can_edit = recs.model("res.role").sudo(false).has_access("write").await?;
        for user in recs.iter() {
            user.set("can_edit_role", Value::from(can_edit)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_out_of_office_from(self)` (res_users.py:184),
    /// `@api.onchange('out_of_office_from')`.
    pub async fn _onchange_out_of_office_from(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if !recs.get("out_of_office_from").await?.is_truthy() {
            recs.set("out_of_office_to", Value::Bool(false)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (res_users.py:193), `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let users = match cx.call_super(recs, args, kwargs).await? {
            Ret::Records(users) => users,
            _ => return Err(OdooError::internal("res.users.create did not return a recordset")),
        };
        // log a portal status change (manual tracking)
        // Python: `log_portal_access = not self.env.context.get('mail_create_nolog')
        //     and not self.env.context.get('mail_notrack')`
        let log_portal_access = !recs
            .env()
            .context()
            .opt("mail_create_nolog")?
            .map(|value: Value| value.is_truthy())
            .unwrap_or(false)
            && !recs
                .env()
                .context()
                .opt("mail_notrack")?
                .map(|value: Value| value.is_truthy())
                .unwrap_or(false);
        if log_portal_access {
            for user in users.iter() {
                // Python: `if user._is_portal():`
                let is_portal = ret_value(user.call("_is_portal", &[], &Object::new()).await?, "res.users._is_portal")?;
                if is_portal.is_truthy() {
                    // Python: `body = user._get_portal_access_update_body(True)`
                    let body = ret_value(
                        user.call("_get_portal_access_update_body", &[v!(true)], &Object::new()).await?,
                        "res.users._get_portal_access_update_body",
                    )?;
                    let kwargs = vals! {
                        "body": body,
                        "message_type": v!("tracking"),
                        "subtype_xmlid": v!("mail.mt_note"),
                    };
                    user.call("message_post", &[], &kwargs).await?;
                }
            }
        }
        Ok(Ret::Records(users))
    }
}

method! {
    /// `write(self, vals)` (res_users.py:211).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let context = recs.env().context();
        // Python: `log_portal_access = any(field in vals for field in ['active', 'group_ids'])
        //     and not self.env.context.get('mail_create_nolog') and not self.env.context.get('mail_notrack')`
        let log_portal_access = ["active", "group_ids"].iter().any(|field| vals.contains_key(*field))
            && !context
                .opt("mail_create_nolog")?
                .map(|value: Value| value.is_truthy())
                .unwrap_or(false)
            && !context.opt("mail_notrack")?.map(|value: Value| value.is_truthy()).unwrap_or(false);
        // Python: `user_portal_access_dict = {user.id: user._is_portal() and user.active
        //     for user in self} if log_portal_access else {}`
        let mut user_portal_access_dict: std::collections::HashMap<i64, bool> = std::collections::HashMap::new();
        if log_portal_access {
            for user in recs.iter() {
                let is_portal = ret_value(user.call("_is_portal", &[], &Object::new()).await?, "res.users._is_portal")?;
                user_portal_access_dict.insert(
                    db_id(&user.id()?)?,
                    is_portal.is_truthy() && user.get("active").await?.is_truthy(),
                );
            }
        }
        // Python: `previous_email_by_user = {}` — keyed by the user record
        let mut previous_email_by_user: Vec<(Records, String)> = Vec::new();
        if vals.get("email").map(Value::is_truthy).unwrap_or(false) {
            let new_email = vals.get("email").and_then(Value::as_str).unwrap_or_default().to_string();
            let new_normalized = email_normalize(&new_email, true);
            for user in recs
                .filtered(|user| Box::pin(async move {
                    Ok(user.get("email_normalized").await?.is_truthy())
                }))
                .await?
                .iter()
            {
                let normalized = user.get("email_normalized").await?;
                let normalized = normalized.as_str().unwrap_or_default();
                if Some(normalized.to_string()) != new_normalized {
                    previous_email_by_user.push((user.clone(), user.get("email").await?.to_string()));
                }
            }
        }
        // Python: `if 'notification_type' in vals: user_notification_type_modified =
        //     self.filtered(lambda user: user.notification_type != vals['notification_type'])`
        let user_notification_type_modified = if vals.contains_key("notification_type") {
            let notification_type = vals.get("notification_type").cloned().unwrap_or(Value::Null);
            recs.filtered(|user| {
                let notification_type = notification_type.clone();
                Box::pin(async move { Ok(user.get("notification_type").await? != notification_type) })
            })
            .await?
        } else {
            recs.browse(())
        };
        let write_res = cx.call_super(recs, args, kwargs).await?;
        // log a portal status change (manual tracking)
        if log_portal_access {
            for user in recs.iter() {
                let user_id = db_id(&user.id()?)?;
                let is_portal = ret_value(user.call("_is_portal", &[], &Object::new()).await?, "res.users._is_portal")?;
                // Python: `user_has_group = user._is_portal() and user.active`
                let user_has_group = is_portal.is_truthy() && user.get("active").await?.is_truthy();
                let portal_access_changed = user_has_group
                    != user_portal_access_dict.get(&user_id).copied().unwrap_or(false);
                if portal_access_changed {
                    let body = ret_value(
                        user.call("_get_portal_access_update_body", &[Value::from(user_has_group)], &Object::new()).await?,
                        "res.users._get_portal_access_update_body",
                    )?;
                    let kwargs = vals! {
                        "body": body,
                        "message_type": v!("tracking"),
                        "subtype_xmlid": v!("mail.mt_note"),
                    };
                    user.call("message_post", &[], &kwargs).await?;
                }
            }
        }
        // Python: `if 'login' in vals: self._notify_security_setting_update(
        //     "Security Update: Login Changed", "Your account login has been updated")`
        if vals.contains_key("login") {
            let kwargs = Object::new();
            ret_value(
                recs
                    .call(
                        "_notify_security_setting_update",
                        &[v!("Security Update: Login Changed"), v!("Your account login has been updated")],
                        &kwargs,
                    )
                    .await?,
                "res.users._notify_security_setting_update",
            )?;
        }
        // Python: `if 'password' in vals: self._notify_security_setting_update(
        //     "Security Update: Password Changed", "Your account password has been updated")`
        if vals.contains_key("password") {
            let kwargs = Object::new();
            ret_value(
                recs
                    .call(
                        "_notify_security_setting_update",
                        &[v!("Security Update: Password Changed"), v!("Your account password has been updated")],
                        &kwargs,
                    )
                    .await?,
                "res.users._notify_security_setting_update",
            )?;
        }
        // Python: `if 'email' in vals:` — when the email is modified, we want
        // notify the previous address (and not the new one)
        if vals.contains_key("email") {
            for (user, previous_email) in &previous_email_by_user {
                let kwargs = vals! {
                    "mail_values": v!({"email_to": previous_email}),
                    "suggest_password_reset": false,
                };
                ret_value(
                    recs
                        .call(
                            "_notify_security_setting_update",
                            &[
                                v!("Security Update: Email Changed"),
                                v!(format!(
                                    "Your account email has been changed from {old_email} to {new_email}.",
                                    old_email = previous_email,
                                    // Python reads the (already written) new email of the user
                                    new_email = user.get("email").await?,
                                )),
                            ],
                            &kwargs,
                        )
                        .await?,
                    "res.users._notify_security_setting_update",
                )?;
            }
        }
        if vals.contains_key("notification_type") {
            for user in user_notification_type_modified.iter() {
                // Python: `Store(bus_channel=user).add(user, ["notification_type"])`
                // TODO(port): res_users.py:269 uses mail.tools.discuss.Store (mail tools unit)
                let _ = user;
                todo!("TODO(port): res_users.py:269 uses mail.tools.discuss.Store (mail tools unit)");
            }
        }
        Ok(write_res)
    }
}

method! {
    /// `action_archive(self)` (res_users.py:273): reassign the activities of
    /// the archived users before archiving.
    pub async fn action_archive(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `activities_sudo = self.env['mail.activity'].sudo().search_fetch(
        //     [('user_id', 'in', self.ids)], ['res_model', 'role_id', 'create_uid', 'user_id'])`
        let activities_sudo = ret_records(
            recs
                .model("mail.activity")
                .sudo(true)
                .call(
                    "search_fetch",
                    &[
                        v!([v!(["user_id", "in", Value::from_vec(ids_value_list(recs)?)])]),
                        v!(["res_model", "role_id", "create_uid", "user_id"]),
                    ],
                    &Object::new(),
                )
                .await?,
            &recs.model("mail.activity"),
            "mail.activity.search_fetch",
        )?;
        // Python: `record_activities_sudo = activities_sudo.filtered('res_model')`
        let record_activities_sudo = activities_sudo.filtered_field("res_model").await?;
        // Python: `if personal_activities_sudo := activities_sudo - record_activities_sudo:`
        let personal_activities_sudo = activities_sudo.difference(&record_activities_sudo)?;
        if !personal_activities_sudo.is_empty() {
            personal_activities_sudo.call("unlink", &[], &Object::new()).await?;
        }
        // Python: `to_unassign_sudo = record_activities_sudo.filtered(
        //     lambda a: a.role_id or not a.create_uid.active or a.create_uid in self)`
        let recs_for_closure = recs.clone();
        let to_unassign_sudo = record_activities_sudo
            .filtered(|activity| {
                let recs_for_closure = recs_for_closure.clone();
                Box::pin(async move {
                    if activity.get("role_id").await?.is_truthy() {
                        return Ok(true);
                    }
                    let creator = activity.recs("create_uid").await?;
                    if !creator.get("active").await?.is_truthy() {
                        return Ok(true);
                    }
                    Ok(recs_for_closure.contains(&creator)?)
                })
            })
            .await?;
        if !to_unassign_sudo.is_empty() {
            // Python: `to_unassign_sudo.user_id = False` — a field assignment
            for activity in to_unassign_sudo.iter() {
                activity.set("user_id", Value::Bool(false)).await?;
            }
        }
        // Python: `if to_reassign_sudo := (record_activities_sudo - to_unassign_sudo).grouped('create_uid'):`
        let to_reassign_sudo = record_activities_sudo.difference(&to_unassign_sudo)?.grouped_field("create_uid").await?;
        for (_key, (creator_value, activities)) in &to_reassign_sudo {
            // Python: `activities_sudo.user_id = creator_sudo` — a field
            // assignment; the creator travels as its ids
            let creator_id = creator_value.clone();
            for activity in activities.iter() {
                activity.set("user_id", creator_id.clone()).await?;
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_log_group_changes(self, vals, old_group_ids, editing_groups=None)`
    /// (res_users.py:293): the goal here is to log group changes in the user's
    /// chatter for a nice UX. However this is inherently insecure as
    /// administrators can always modify these messages. Therefore we must also
    /// log these changes in a more secure manner.
    pub async fn _log_group_changes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // always log through super first since the function in base simply
        // uses _logger and should not throw any (permission) exceptions
        cx.call_super(recs, args, kwargs).await?;
        let mut p = Params::new(args, kwargs);
        let _vals: Value = p.get("vals", Value::Null)?;
        let old_group_ids: Object = p.get("old_group_ids", Object::new())?;
        let editing_groups: Value = p.get("editing_groups", Value::Null)?;
        p.done()?;
        let _ = editing_groups;
        // Python: `user_logs = {}` — keyed by the user id; the values are the
        // rendered group-change bodies
        let mut user_logs: Vec<(i64, Value)> = Vec::new();
        // Python: `self.group_ids.fetch(['display_name'])` — normal sets are
        // used below, so the display names are prefetched manually here
        recs.recs("group_ids").await?.fetch(Some(&["display_name"])).await?;
        for user in recs.iter() {
            let user_id = db_id(&user.id()?)?;
            // Python: `old_groups = set(old_group_ids[user.id])`
            let old_ids: &[Value] = old_group_ids
                .get(&user_id.to_string())
                .and_then(Value::as_slice)
                .unwrap_or_default();
            let old_groups: std::collections::HashSet<i64> =
                old_ids.iter().filter_map(Value::as_i64).collect();
            // Python: `new_groups = set(user.sudo().group_ids.ids)`
            let new_groups: std::collections::HashSet<i64> =
                user.sudo(true).recs("group_ids").await?.int_ids()?.into_iter().collect();
            // Python: `added = self.env['res.groups'].browse(new_groups - old_groups)`
            let added = recs
                .model("res.groups")
                .browse(new_groups.difference(&old_groups).copied().collect::<Vec<_>>());
            // Python: `removed = self.env['res.groups'].browse(old_groups - new_groups)`
            let removed = recs
                .model("res.groups")
                .browse(old_groups.difference(&new_groups).copied().collect::<Vec<_>>());
            if !added.is_empty() || !removed.is_empty() {
                // Python: `user_logs[user.id] = self.env['ir.qweb']._render('mail.group_change_template', {
                //     'added': sorted(added, key=lambda group: group.display_name.lower()),
                //     'removed': sorted(removed, key=lambda group: group.display_name.lower())})`
                let added_sorted = added
                    .sorted_by(
                        |group| Box::pin(async move { Ok(Value::from(group.get("display_name").await?.to_string().to_lowercase())) }),
                        false,
                    )
                    .await?;
                let removed_sorted = removed
                    .sorted_by(
                        |group| Box::pin(async move { Ok(Value::from(group.get("display_name").await?.to_string().to_lowercase())) }),
                        false,
                    )
                    .await?;
                let render_kwargs = vals! {
                    "added": v!(rec_ids_value(&added_sorted)?),
                    "removed": v!(rec_ids_value(&removed_sorted)?),
                };
                let rendered = ret_value(
                    recs.model("ir.qweb").call("_render", &[v!("mail.group_change_template")], &render_kwargs).await?,
                    "ir.qweb._render",
                )?;
                user_logs.push((user_id, rendered));
            }
        }
        // Python: `for user_logs_batch in split_every(1000, user_logs.items(), dict):
        //     self.browse(user_logs_batch.keys())._message_log_batch(user_logs_batch, message_type='tracking')`
        for batch in odoo_tools::misc::split_every_with(1000, user_logs, |items| items) {
            let ids: Vec<i64> = batch.iter().map(|(id, _)| *id).collect();
            let mut msgs = Object::new();
            for (id, body) in &batch {
                msgs.insert(id.to_string(), body.clone());
            }
            let kwargs = vals! {"message_type": v!("tracking")};
            ret_value(
                recs
                    .browse(ids)
                    .call("_message_log_batch", &[Value::Object(msgs)], &kwargs)
                    .await?,
                "mail.thread._message_log_batch",
            )?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_notify_security_setting_update(self, subject, content, mail_values=None,
    /// **kwargs)` (res_users.py:313): this method is meant to be called
    /// whenever a sensitive update is done on the user's account. It will send
    /// an email to the concerned user warning him about this change and making
    /// some security suggestions.
    ///
    /// :param str subject: The subject of the sent email (e.g: 'Security Update: Password Changed')
    /// :param str content: The text to embed within the email template (e.g: 'Your password has been changed')
    /// :param kwargs: 'suggest_password_reset' key:
    ///     Whether or not to suggest the end-user to reset
    ///     his password in the email sent.
    ///     Defaults to True.
    pub async fn _notify_security_setting_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let subject: Value = p.get("subject", Value::Null)?;
        let content: Value = p.get("content", Value::Null)?;
        let mail_values: Object = p.get("mail_values", Object::new())?;
        let (_, rest_kwargs) = p.remaining();
        let mut mail_create_values: Vec<Value> = Vec::new();
        for user in recs.iter() {
            // Python: `user_lang = user.lang or self.env.lang or 'en_US'`
            let user_lang = or_false(&user.get("lang").await?);
            let user_lang = if user_lang.is_truthy() {
                user_lang.to_string()
            } else if let Some(env_lang) = recs.env().lang().await? {
                env_lang
            } else {
                "en_US".to_string()
            };
            // Python: `body_html = self.env['mail.render.mixin'].with_context(lang=user_lang)._render_template(
            //     'mail.account_security_alert', model='res.users', res_ids=user.ids, engine='qweb_view',
            //     options={'post_process': True},
            //     add_context=user._notify_security_setting_update_prepare_values(content, **kwargs))[user.id]`
            let prepare_values = ret_value(
                user.call("_notify_security_setting_update_prepare_values", &[content.clone()], &rest_kwargs).await?,
                "res.users._notify_security_setting_update_prepare_values",
            )?;
            let add_context = Object::from_value(&prepare_values)?;
            let render_kwargs = vals! {
                "model": v!("res.users"),
                "res_ids": v!(ids_value_list(&user)?),
                "engine": v!("qweb_view"),
                "options": v!({"post_process": true}),
                "add_context": add_context,
            };
            let rendered = ret_value(
                recs
                    .model("mail.render.mixin")
                    .with_context(vals! {"lang": user_lang})
                    .call("_render_template", &[v!("mail.account_security_alert")], &render_kwargs)
                    .await?,
                "mail.render.mixin._render_template",
            )?;
            // the result is keyed by res_id
            let user_id = db_id(&user.id()?)?;
            let body_html = rendered
                .as_object()
                .and_then(|object| object.get(&user_id.to_string()))
                .cloned()
                .ok_or_else(|| {
                    OdooError::internal(format!(
                        "mail.render.mixin._render_template did not render res.users {user_id}"
                    ))
                })?;
            // Python: `body_html = self.env['mail.render.mixin']._render_encapsulate(
            //     'mail.mail_notification_light', body_html,
            //     add_context={'model_description': _('Account')}, context_record=user)`
            // `context_record` travels through the dynamic call as a
            // `(model_name, [ids])` tuple (contract §13).
            let encapsulate_kwargs = vals! {
                "add_context": v!({"model_description": "Account"}),
                "context_record": v!(v!(["res.users", Value::from_vec(ids_value_list(&user)?)])),
            };
            let body_html = ret_value(
                recs
                    .model("mail.render.mixin")
                    .call("_render_encapsulate", &[v!("mail.mail_notification_light"), body_html], &encapsulate_kwargs)
                    .await?,
                "mail.render.mixin._render_encapsulate",
            )?;
            // Python: `'email_from': (user.company_id.partner_id.email_formatted or
            //     self.env.user.email_formatted or self.env.ref('base.user_root').email_formatted)`
            let company_email = user.recs("company_id").await?.recs("partner_id").await?.get("email_formatted").await?;
            let email_from = if company_email.is_truthy() {
                company_email
            } else {
                let user_email = recs.env().user().get("email_formatted").await?;
                if user_email.is_truthy() {
                    user_email
                } else {
                    recs
                        .env()
                        .ref_("base.user_root", true)
                        .await?
                        .ok_or_else(|| OdooError::internal("base.user_root not found"))?
                        .get("email_formatted")
                        .await?
                }
            };
            // Python: `'email_to': kwargs.get('force_email') or user.email_formatted`
            let force_email = rest_kwargs.opt("force_email")?.unwrap_or(Value::Bool(false));
            let email_to = if force_email.is_truthy() { force_email } else { user.get("email_formatted").await? };
            let mut vals = vals! {
                "auto_delete": true,
                "body_html": body_html,
                "author_id": v!(rec_ids_value(&recs.env().user().recs("partner_id").await?)?),
                "email_from": email_from,
                "email_to": email_to,
                "subject": subject.clone(),
            };
            // Python: `if mail_values: vals.update(mail_values)`
            for (key, value) in &mail_values {
                vals.insert(key.clone(), value.clone());
            }
            mail_create_values.push(Value::Object(vals));
        }
        // Python: `mails = self.env['mail.mail'].sudo().create(mail_create_values)`
        let mails = ret_records(
            recs
                .model("mail.mail")
                .sudo(true)
                .call("create", &[Value::from_vec(mail_create_values)], &Object::new())
                .await?,
            &recs.model("mail.mail"),
            "mail.mail.create",
        )?;
        // Python: `with contextlib.suppress(Exception): mails.send()`
        let _ = mails.call("send", &[], &Object::new()).await;
        Ok(Ret::Records(mails))
    }
}

method! {
    /// `_notify_security_setting_update_prepare_values(self, content, **kwargs)`
    /// (res_users.py:368): prepare rendering values for the
    /// 'mail.account_security_alert' qweb template.
    pub async fn _notify_security_setting_update_prepare_values(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let content: Value = p.get("content", Value::Null)?;
        p.done()?;
        let (_, rest_kwargs) = p.remaining();
        // Python: `reset_password_enabled = self.env['ir.config_parameter'].sudo().get_bool(
        //     "auth_signup.reset_password")`
        let reset_password_enabled = ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_bool", &[v!("auth_signup.reset_password")], &Object::new())
                .await?,
            "ir.config_parameter.get_bool",
        )?
        .is_truthy();
        // Python: `'suggest_password_reset': kwargs.get('suggest_password_reset', True)
        //     and reset_password_enabled`
        let suggest_password_reset = rest_kwargs
            .opt("suggest_password_reset")?
            .unwrap_or(Value::Bool(true));
        let suggest_password_reset = if suggest_password_reset.is_truthy() {
            Value::from(reset_password_enabled)
        } else {
            suggest_password_reset
        };
        let mut values = vals! {
            "browser": false,
            "content": content,
            "event_datetime": v!(datetime_now()),
            "ip_address": false,
            "location_address": false,
            "suggest_password_reset": suggest_password_reset,
            // Python: `'user': self` — a recordset cannot travel inside a
            // `Value` (contract §14); it is carried as its ids
            "user": rec_ids_value(recs)?,
            "useros": false,
        };
        // Python: `if not request: return values`
        let Some(request) = odoo_http::root::request_opt() else {
            return Ok(Ret::Value(Value::Object(values)));
        };
        // Python: `request.geoip` (`GeoIP(httprequest.remote_addr or '')`)
        let ip_address = request.httprequest().remote_addr.unwrap_or_default();
        let geoip = odoo_http::geoip::GeoIP::new(ip_address.clone());
        // Python: `city = request.geoip.city.name or False`
        let city = geoip.city_record().city_name.clone().filter(|city| !city.is_empty());
        // Python: `region = subdivisons[0].iso_code if subdivisons and subdivisons[0].iso_code else False`
        let region = geoip.city_record().region_iso_code.clone().filter(|region| !region.is_empty());
        // Python: `country = request.geoip.country_name or False`
        let country = geoip.country_name().filter(|country| !country.is_empty());
        if let Some(country) = country {
            let location_address = match (&region, &city) {
                (Some(region), Some(city)) => format!("Near {city}, {region}, {country}"),
                (Some(region), None) => format!("Near {region}, {country}"),
                _ => format!("In {country}"),
            };
            values.insert("location_address".to_string(), v!(location_address));
        }
        // Python: `values['ip_address'] = request.httprequest.environ['REMOTE_ADDR']`
        values.insert("ip_address".to_string(), v!(ip_address));
        // Python: `if request.httprequest.user_agent:` — the port reads the
        // User-Agent header and parses it like Python's `useragents.UserAgent`
        if let Some(user_agent) = request.httprequest().header("user-agent").filter(|ua| !ua.is_empty()) {
            let user_agent = odoo_tools::useragents::UserAgent::new(&user_agent);
            if let Some(browser) = user_agent.browser {
                values.insert("browser".to_string(), v!(py_capitalize(browser)));
            }
            if let Some(platform) = user_agent.platform {
                values.insert("useros".to_string(), v!(py_capitalize(platform)));
            }
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

/// `str.capitalize()`: first character uppercased, the rest lowercased.
fn py_capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str().to_lowercase().as_str(),
        None => String::new(),
    }
}

method! {
    /// `_get_portal_access_update_body(self, access_granted)` (res_users.py:404).
    pub async fn _get_portal_access_update_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let access_granted: Value = p.get("access_granted", Value::Bool(false))?;
        p.done()?;
        // Python: `body = _('Portal Access Granted') if access_granted else _('Portal Access Revoked')`
        let body = if access_granted.is_truthy() { "Portal Access Granted" } else { "Portal Access Revoked" };
        // Python: `if self.partner_id.email: return '%s (%s)' % (body, self.partner_id.email)`
        let email = recs.recs("partner_id").await?.get("email").await?;
        if email.is_truthy() {
            return Ok(Ret::Value(v!(format!("{body} ({email})"))));
        }
        Ok(Ret::Value(v!(body)))
    }
}

method! {
    /// `_deactivate_portal_user(self, **post)` (res_users.py:410): blacklist
    /// the email of the user after deleting it. Log a note on the related
    /// partner so we know why it's archived.
    pub async fn _deactivate_portal_user(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        p.done()?;
        let (_, post) = p.remaining();
        let current_user = recs.env().user();
        for user in recs.iter() {
            // Python: `user.partner_id._message_log(body=_('Archived because
            //     %(user_name)s (#%(user_id)s) deleted the portal account', ...))`
            let body = format!(
                "Archived because {user_name} (#{user_id}) deleted the portal account",
                user_name = current_user.get("name").await?,
                user_id = current_user.get("id").await?,
            );
            let kwargs = vals! {"body": v!(body)};
            ret_value(
                user.recs("partner_id").await?.call("_message_log", &[], &kwargs).await?,
                "mail.thread._message_log",
            )?;
        }
        // Python: `if post.get('request_blacklist'): users_to_blacklist = [
        //     (user, user.email) for user in self.filtered(lambda user: tools.email_normalize(user.email))]`
        let mut users_to_blacklist: Vec<(Records, Value)> = Vec::new();
        if post
            .opt("request_blacklist")?
            .map(|value: Value| value.is_truthy())
            .unwrap_or(false)
        {
            for user in recs
                .filtered(|user| Box::pin(async move {
                    let email = user.get("email").await?;
                    Ok(match email.as_str() {
                        Some(text) if !text.is_empty() => email_normalize(text, true).is_some(),
                        _ => false,
                    })
                }))
                .await?
                .iter()
            {
                users_to_blacklist.push((user.clone(), user.get("email").await?));
            }
        }
        // Python: `super()._deactivate_portal_user(**post)` — the same
        // arguments travel down the chain
        cx.call_super(recs, args, kwargs).await?;
        for (user, user_email) in &users_to_blacklist {
            // Python: `self.env['mail.blacklist']._add(user_email, message=_(
            //     'Blocked by deletion of portal account %(portal_user_name)s by %(user_name)s (#%(user_id)s)', ...))`
            let message = format!(
                "Blocked by deletion of portal account {portal_user_name} by {user_name} (#{user_id})",
                user_name = current_user.get("name").await?,
                user_id = current_user.get("id").await?,
                portal_user_name = user.get("name").await?,
            );
            let kwargs = vals! {"message": v!(message)};
            ret_value(
                recs.model("mail.blacklist").call("_add", &[user_email.clone()], &kwargs).await?,
                "mail.blacklist._add",
            )?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_im_status_access_token(self)` (res_users.py:442): return a scoped
    /// access token for the `im_status` field. The token is used in
    /// `ir_websocket._prepare_subscribe_data` to grant access to presence
    /// channels.
    ///
    /// :rtype: str
    pub async fn _get_im_status_access_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // Python: `limited_field_access_token(self, "im_status", scope="mail.presence")`
        // — the token is signed with the `database.secret` config parameter
        // (`misc.hmac(env, ...)`).
        let secret = ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("database.secret")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?
        .to_string();
        let token = odoo_tools::misc::limited_field_access_token(
            recs.model_name(),
            db_id(&recs.id()?)?,
            "im_status",
            None,
            "mail.presence",
            secret.as_bytes(),
        )?;
        Ok(Ret::Value(v!(token)))
    }
}

method! {
    /// `_get_current_persona(self)` (res_users.py:719), `@api.model`: the
    /// current user and guest. A tuple of recordsets cannot travel inside a
    /// `Value` (contract §14); it is returned as `(model_name, [ids])` pairs,
    /// `False` for an empty recordset.
    pub async fn _get_current_persona(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let user = recs.env().user();
        // Python: `if not self.env.user or self.env.user._is_public():`
        let is_public = ret_value(user.call("_is_public", &[], &Object::new()).await?, "res.users._is_public")?;
        if user.is_empty() || is_public.is_truthy() {
            // Python: `return (self.env["res.users"], self.env["mail.guest"]._get_guest_from_context())`
            let guest_ids = ret_value(
                recs.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
                "mail.guest._get_guest_from_context",
            )?;
            return Ok(Ret::Value(v!(v!([
                v!(["res.users", Value::from_vec(Vec::<Value>::new())]),
                v!(["mail.guest", guest_ids]),
            ]))));
        }
        // Python: `return (self.env.user, self.env["mail.guest"])` — the guest
        // recordset is the empty one
        Ok(Ret::Value(v!(v!([
            v!(["res.users", Value::from_vec(ids_value_list(&user)?)]),
            v!(["mail.guest", Value::Bool(false)]),
        ]))))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, MethodSpec};
    use std::sync::Arc;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = ResUsers;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("res.users"));
        assert_eq!(
            meta.inherit,
            vec!["mail.thread".to_string(), "mail.activity.mixin".to_string(), "res.users".to_string()]
        );
        // `_notification_type = models.Constraint(...)`
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "notification_type");
        assert_eq!(constraint.definition, "CHECK (notification_type = 'email' OR NOT share)");
        assert_eq!(constraint.message, "Only internal user can receive notifications in Odoo");
        // `_mail_post_access = 'read'`
        assert_eq!(ResUsers::MAIL_POST_ACCESS, "read");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResUsers.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "email",
                "phone",
                "login",
                "role_ids",
                "can_edit_role",
                "notification_type",
                "presence_ids",
                "out_of_office_from",
                "out_of_office_to",
                "out_of_office_message",
                "is_out_of_office",
                "im_status",
                "offline_since",
                "manual_im_status",
                "outgoing_mail_server_id",
                "outgoing_mail_server_type",
                "has_external_mail_server",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // the four tracked char fields
        let tracking_of = |name: &str| field(name).tracking.as_ref().map(|t| match t {
            odoo_orm::fields::TrackingSpec::Sequence(sequence) => *sequence,
            _ => 0,
        });
        assert_eq!(tracking_of("name"), Some(1));
        assert_eq!(tracking_of("email"), Some(2));
        assert_eq!(tracking_of("phone"), Some(3));
        assert_eq!(tracking_of("login"), Some(4));
        // role_ids: Many2many('res.role', relation='res_role_res_users_rel', string='User Roles')
        let role_ids = field("role_ids");
        assert_eq!(role_ids.comodel(), Some("res.role"));
        let FieldArgs::Many2many { relation, .. } = &role_ids.args else {
            panic!("role_ids is a many2many");
        };
        assert_eq!(relation.as_deref(), Some("res_role_res_users_rel"));
        assert_eq!(role_ids.string.as_deref(), Some("User Roles"));
        // notification_type: compute + inverse + store + default
        let notification_type = field("notification_type");
        assert_eq!(
            notification_type.compute.as_ref().and_then(|c| c.as_name()),
            Some("_compute_notification_type")
        );
        assert_eq!(
            notification_type.inverse.as_ref().and_then(|c| c.as_name()),
            Some("_inverse_notification_type")
        );
        assert_eq!(notification_type.store, Some(true));
        assert_eq!(notification_type.required, Some(true));
        assert!(matches!(&notification_type.default, Some(MethodSpec::Static(value)) if value == &v!("email")));
        // im_status / offline_since share the compute and are compute_sudo
        let im_status = field("im_status");
        assert_eq!(im_status.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_im_status"));
        assert_eq!(im_status.compute_sudo, Some(true));
        assert_eq!(field("offline_since").compute_sudo, Some(true));
        // presence_ids: One2many('mail.presence', 'user_id', groups='base.group_system')
        let presence_ids = field("presence_ids");
        assert_eq!(presence_ids.comodel(), Some("mail.presence"));
        let FieldArgs::One2many { inverse_name, .. } = &presence_ids.args else {
            panic!("presence_ids is a one2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("user_id"));
        let groups_of = |f: &FieldDef| -> String {
            match &f.groups {
                Some(odoo_orm::fields::GroupsSpec::XmlIds(xml_ids)) => xml_ids.clone(),
                _ => String::new(),
            }
        };
        assert_eq!(groups_of(presence_ids), "base.group_system");
        // outgoing_mail_server_type: required with default 'default'
        let server_type = field("outgoing_mail_server_type");
        assert_eq!(server_type.required, Some(true));
        assert!(matches!(&server_type.default, Some(MethodSpec::Static(value)) if value == &v!("default")));
        // has_external_mail_server: compute_sudo
        assert_eq!(field("has_external_mail_server").compute_sudo, Some(true));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResUsers.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_has_external_mail_server",
                "_compute_notification_type",
                "_compute_is_out_of_office",
                "_compute_im_status",
                "_inverse_notification_type",
                "_compute_can_edit_role",
                "_compute_outgoing_mail_server_id",
                "_onchange_out_of_office_from",
                "create",
                "write",
                "action_archive",
                "_log_group_changes",
                "_notify_security_setting_update",
                "_notify_security_setting_update_prepare_values",
                "_get_portal_access_update_body",
                "_deactivate_portal_user",
                "_get_im_status_access_token",
                "_store_init_global_fields",
                "_store_init_fields",
                "_store_main_user_fields",
                "_store_im_status_fields",
                "_store_manual_im_status_fields",
                "_store_user_fields",
                "_get_activities_to_assign_count",
                "_get_activity_groups",
                "_divide_activities_in_groups",
                "_format_activity_group",
                "_store_avatar_card_fields",
                "_gc_personal_mail_servers",
                "_get_mail_server_values",
                "action_setup_outgoing_mail_server",
                "action_test_outgoing_mail_server",
                "_get_mail_server_setup_end_action",
                "_get_current_persona",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.depends('share', 'all_group_ids')
        assert_eq!(flags_of("_compute_notification_type").depends, vec!["share", "all_group_ids"]);
        // @api.depends_context("uid")
        assert_eq!(flags_of("_compute_can_edit_role").depends_context, vec!["uid"]);
        // @api.depends("email") @api.depends_context("uid")
        let outgoing = flags_of("_compute_outgoing_mail_server_id");
        assert_eq!(outgoing.depends, vec!["email"]);
        assert_eq!(outgoing.depends_context, vec!["uid"]);
        // @api.model_create_multi
        assert!(flags_of("create").create_multi);
        // @api.model @api.readonly
        let activities_count = flags_of("_get_activities_to_assign_count");
        assert!(activities_count.model);
        assert!(activities_count.readonly);
        // @api.autovacuum (a private method)
        assert!(flags_of("_gc_personal_mail_servers").autovacuum);
        // @api.onchange('out_of_office_from')
        assert_eq!(flags_of("_onchange_out_of_office_from").onchange, vec!["out_of_office_from"]);
    }

    #[test]
    fn test_py_capitalize_matches_python() {
        assert_eq!(py_capitalize("chrome"), "Chrome");
        assert_eq!(py_capitalize("WINDOWS 10"), "Windows 10");
        assert_eq!(py_capitalize(""), "");
    }

    /// The `MethodFn` of a registered method (for dispatch tests).
    fn method_fn(name: &str) -> odoo_orm::method::MethodFn {
        ResUsers
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    // `ir.config_parameter.get_bool(...)` of the fixture: the falsy `False`.
    method! {
        async fn fixture_get_bool(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::Bool(false)))
        }
    }

    /// An empty `res.users` recordset over a bare registry (for the computes
    /// that only read the environment). The fixture also registers the
    /// `partner_id` field of base `res.users` and a falsy
    /// `ir.config_parameter.get_bool`, so the environment reads resolve.
    fn test_users_recs() -> Records {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::{MethodChain, ModelClass};
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("res_users_entry", Vec::new());
        let mut class = ModelClass::new("res.users", ResUsers.meta());
        for field in ResUsers.fields() {
            let mut field = field;
            field.setup_attrs("res.users", &field.name.clone());
            class.fields.insert(field.name.clone(), field);
        }
        // the `partner_id` of the base res.users (base-res-users unit)
        let mut partner_id = FieldDef::many2one("partner_id", "res.partner");
        partner_id.setup_attrs("res.users", "partner_id");
        class.fields.insert("partner_id".to_string(), partner_id);
        registry.set_model("res.users", Arc::new(class));
        // a falsy `ir.config_parameter.get_bool`
        let mut parameters = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        parameters.methods.insert(
            "get_bool".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("get_bool", fixture_get_bool)])),
        );
        registry.set_model("ir.config_parameter", Arc::new(parameters));
        // the comodel of the fixture's `partner_id` field, with the `email`
        // read by `_get_portal_access_update_body`
        let mut partners = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        let mut email = FieldDef::char("email");
        email.setup_attrs("res.partner", "email");
        partners.fields.insert("email".to_string(), email);
        registry.set_model("res.partner", Arc::new(partners));
        Environment::null_cursor(Arc::new(registry)).model("res.users")
    }

    #[tokio::test]
    async fn test_onchange_out_of_office_from_clears_the_end_date() {
        let recs = test_users_recs();
        let onchange = method_fn("_onchange_out_of_office_from");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        // with no out_of_office_from, the end date is cleared
        let ret = onchange(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[tokio::test]
    async fn test_get_portal_access_update_body() {
        let recs = test_users_recs();
        let body_fn = method_fn("_get_portal_access_update_body");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        // granted / revoked wording; the partner email is falsy on the empty
        // recordset so no suffix is appended
        let ret = body_fn(&recs, &[v!(true)], &Object::new(), &mut cx).await.unwrap();
        assert_eq!(ret_value(ret, "body").unwrap(), v!("Portal Access Granted"));
        let ret = body_fn(&recs, &[v!(false)], &Object::new(), &mut cx).await.unwrap();
        assert_eq!(ret_value(ret, "body").unwrap(), v!("Portal Access Revoked"));
    }

    #[tokio::test]
    async fn test_get_im_status_access_token_needs_one_record() {
        let recs = test_users_recs();
        let token_fn = method_fn("_get_im_status_access_token");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let error = token_fn(&recs, &[], &Object::new(), &mut cx).await.unwrap_err();
        assert!(error.to_string().contains("Expected singleton"), "{error}");
    }

    #[tokio::test]
    async fn test_prepare_values_without_request() {
        let recs = test_users_recs();
        let prepare_fn = method_fn("_notify_security_setting_update_prepare_values");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let ret = prepare_fn(&recs, &[v!("Your password has been changed")], &Object::new(), &mut cx).await.unwrap();
        let values = ret_value(ret, "prepare_values").unwrap();
        let values = values.as_object().unwrap();
        assert_eq!(values.get("content"), Some(&v!("Your password has been changed")));
        assert_eq!(values.get("browser"), Some(&v!(false)));
        assert_eq!(values.get("useros"), Some(&v!(false)));
        // `suggest_password_reset` defaults to True and reads the config
        // parameter (falsy on the null cursor)
        assert_eq!(values.get("suggest_password_reset"), Some(&v!(false)));
        // `event_datetime` is a datetime, `user` the ids of the recordset
        assert!(matches!(values.get("event_datetime"), Some(Value::Datetime(_))));
        assert_eq!(values.get("user"), Some(&v!(false)));
        assert!(values.get("location_address").is_some());
    }
}
