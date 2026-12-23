//! Port of the `DiscussChannelMember` model of
//! `odoo/addons/mail/models/discuss/discuss_channel_member.py` (unit
//! mail-mdl-discuss_discuss_channel_last_interest_update): the model
//! description (`discuss.channel.member`), its fields, constraints and
//! indexes, the computes / searches / constraints, and the CRUD methods.
//! The RTC and read-state helpers live in [`super::channel_member_rtc`], the
//! Store hooks in [`super::channel_member_store`].

use std::collections::HashMap;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DefaultFn, FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;
use odoo_orm::table_objects::TableObject;
use odoo_tools::sql::{SQL, SqlArg};

use super::{
    db_id, domain_value, ids_of_value, ids_value_list, leaf, or_false, rec_ids_value, records_ids_eq,
    ret_records, ret_value,
};

/// `[(value, label), ...]` as the static selection of a field.
pub(crate) fn selection(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(
        pairs
            .iter()
            .map(|(value, label)| (value.to_string(), label.to_string()))
            .collect(),
    )
}

/// `SFU_MODE_THRESHOLD = 3` (discuss_channel_member.py:18): the session count
/// from which a call is promoted to the SFU server.
pub(crate) const SFU_MODE_THRESHOLD: usize = 3;

/// The default of `last_interest_dt`:
/// `default=lambda self: fields.Datetime.now() - timedelta(seconds=1)`.
fn last_interest_dt_default() -> DefaultFn {
    Arc::new(|_recs: &Records| {
        Box::pin(async {
            Ok::<Value, OdooError>(Value::Datetime(
                odoo_orm::fields_temporal::datetime_now() - chrono::Duration::seconds(1),
            ))
        })
    })
}

/// `class DiscussChannelMember(models.Model)` (discuss_channel_member.py:22).
pub struct DiscussChannelMember;

impl ModelDef for DiscussChannelMember {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'discuss.channel.member'`,
        // `_inherit = ["bus.listener.mixin", "bus.sync.mixin"]`,
        // `_description = "Channel Member"`,
        // `_rec_names_search = ("channel_id", "partner_id", "guest_id")`.
        // `_bypass_create_check = {}` has no ModelMeta equivalent: the
        // identity-sentinel travels through the context as the string
        // `crate::BYPASS_CREATE_CHECK` (see `create`).
        ModelMeta {
            inherit: vec!["bus.listener.mixin".into(), "bus.sync.mixin".into()],
            ..ModelMeta::new("discuss.channel.member")
                .description("Channel Member")
                .rec_names_search(&["channel_id", "partner_id", "guest_id"])
        }
        // `_channel_id_id_idx = models.Index("(channel_id, id)")`,
        // `_seen_message_id_idx = models.Index("(channel_id, partner_id, seen_message_id)")`
        // (discuss_channel_member.py:75-76): the SQL object name is the class
        // attribute without its leading underscore (`__set_name__`).
        .index(TableObject::index("channel_id_id_idx", "(channel_id, id)"))
        .index(TableObject::index(
            "seen_message_id_idx",
            "(channel_id, partner_id, seen_message_id)",
        ))
        // `_partner_unique = models.UniqueIndex("(channel_id, partner_id) WHERE partner_id IS NOT NULL")`,
        // `_guest_unique = models.UniqueIndex("(channel_id, guest_id) WHERE guest_id IS NOT NULL")`
        // (discuss_channel_member.py:261-262)
        .index(TableObject::unique_index(
            "partner_unique",
            "(channel_id, partner_id) WHERE partner_id IS NOT NULL",
            "",
        ))
        .index(TableObject::unique_index(
            "guest_unique",
            "(channel_id, guest_id) WHERE guest_id IS NOT NULL",
            "",
        ))
        // `_partner_or_guest_exists = models.Constraint(...)` (line 263)
        .sql_constraint(SqlConstraint::new(
            "partner_or_guest_exists",
            "CHECK((partner_id IS NOT NULL AND guest_id IS NULL) OR (partner_id IS NULL AND guest_id IS NOT NULL))",
            "A channel member must be a partner or a guest.",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // identity (discuss_channel_member.py:30-33)
            FieldDef::many2one("partner_id", "res.partner").string("Partner").ondelete("cascade").index(true),
            FieldDef::many2one("guest_id", "mail.guest").string("Guest").ondelete("cascade").index(true),
            FieldDef::boolean("is_self").compute("_compute_is_self").search("_search_is_self"),
            FieldDef::boolean("can_unlink").compute("_compute_can_unlink"),
            // channel (discuss_channel_member.py:35-42)
            FieldDef::many2one("channel_id", "discuss.channel")
                .string("Channel")
                .ondelete("cascade")
                .required(true)
                .bypass_search_access(true),
            FieldDef::selection("channel_role", selection(&[("owner", "Owner"), ("admin", "Admin")]))
                .string("Channel Role")
                .help(
                    "The role of the member in the channel. The owner can add and remove admins. \
                     The owner and admins can edit the channel and its members.",
                )
                .groups("base.group_system"),
            // state (discuss_channel_member.py:44-70)
            FieldDef::boolean("is_favorite").string("Favorite"),
            FieldDef::many2one("seen_message_id", "mail.message")
                .string("Last Seen")
                .index(IndexSpec::BTreeNotNull),
            FieldDef::integer("new_message_separator")
                .help("Message id before which the separator should be displayed")
                .default(v!(0))
                .required(true),
            FieldDef::integer("message_unread_counter")
                .string("Unread Messages Counter")
                .compute("_compute_message_unread")
                .compute_sudo(true),
            FieldDef::boolean("is_unread")
                .string("Has unread messages")
                .compute("_compute_is_unread")
                .compute_sql("_compute_sql_is_unread")
                .compute_sudo(true),
            FieldDef::selection(
                "custom_notifications",
                selection(&[("all", "All Messages"), ("mentions", "Mentions Only"), ("no_notif", "Nothing")]),
            )
            .string("Customized Notifications")
            .help("Use default from user settings if not specified. This setting will only be applied to channels."),
            FieldDef::datetime("invitation_sent_dt")
                .string("Invitation Sent On")
                .help(
                    "Date and time at which the invitation was last sent to this member. Cleared \
                     when the member joins, so a value means the invitation is still pending.",
                ),
            FieldDef::datetime("mute_until_dt")
                .string("Mute notifications until")
                .help("If set, the member will not receive notifications from the channel until this date."),
            FieldDef::boolean("is_pinned")
                .string("Is pinned on the interface")
                .compute("_compute_is_pinned")
                .search("_search_is_pinned"),
            FieldDef::datetime("unpin_dt")
                .string("Unpin date")
                .index(true)
                .help("Contains the date and time when the channel was unpinned by the user."),
            FieldDef::datetime("last_interest_dt")
                .string("Last Activity")
                .default(last_interest_dt_default())
                .index(true)
                .help(
                    "Contains the date and time of the last interesting event that happened in \
                     this channel for this user. This includes: creating, joining, pinning",
                ),
            FieldDef::datetime("last_seen_dt").string("Last seen date"),
            // RTC (discuss_channel_member.py:72-73)
            FieldDef::one2many("rtc_session_ids", "discuss.channel.rtc.session", "channel_member_id")
                .string("RTC Sessions"),
            FieldDef::many2one("rtc_inviting_session_id", "discuss.channel.rtc.session").string("Ringing session"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.autovacuum (discuss_channel_member.py:78)
            Method::new("_gc_unpin_outdated_sub_channels", _gc_unpin_outdated_sub_channels).autovacuum(true),
            // @api.constrains('partner_id') (line 116)
            Method::new("_contrains_no_public_member", _contrains_no_public_member).constrains(&["partner_id"]),
            // @api.constrains("channel_role", "channel_id") (line 122)
            Method::new("_check_channel_role_supported", _check_channel_role_supported)
                .constrains(&["channel_role", "channel_id"]),
            // def _compute_can_unlink (line 134)
            Method::new("_compute_can_unlink", _compute_can_unlink),
            // @api.constrains("channel_id", "rtc_inviting_session_id") (line 138)
            Method::new("_constrains_rtc_inviting_session_id", _constrains_rtc_inviting_session_id)
                .constrains(&["channel_id", "rtc_inviting_session_id"]),
            // @api.depends_context("uid", "guest") (line 148)
            Method::new("_compute_is_self", _compute_is_self).depends_context(&["uid", "guest"]),
            // def _search_is_self(self, operator, operand) (line 160)
            Method::new("_search_is_self", _search_is_self),
            // def _search_is_pinned(self, operator, operand) (line 168)
            Method::new("_search_is_pinned", _search_is_pinned),
            // @api.depends("channel_id.message_ids", "new_message_separator") (line 185)
            Method::new("_compute_message_unread", _compute_message_unread)
                .depends(&["channel_id.message_ids", "new_message_separator"]),
            // @api.depends("message_unread_counter") (line 212)
            Method::new("_compute_is_unread", _compute_is_unread).depends(&["message_unread_counter"]),
            // def _compute_sql_is_unread(self, table) — the compute_sql hook (line 217)
            Method::new("_compute_sql_is_unread", _compute_sql_is_unread),
            // @api.depends("partner_id.name", "guest_id.name", "channel_id.display_name") (line 237)
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["partner_id.name", "guest_id.name", "channel_id.display_name"]),
            // @api.depends("last_interest_dt", "unpin_dt", "channel_id.last_interest_dt") (line 246)
            Method::new("_compute_is_pinned", _compute_is_pinned)
                .depends(&["last_interest_dt", "unpin_dt", "channel_id.last_interest_dt"]),
            // @api.model def _load_records_create(self, vals_list) (line 268)
            Method::new("_load_records_create", _load_records_create).model(),
            // @api.model_create_multi def create(self, vals_list) (line 291)
            Method::new("create", create).create_multi(),
            // def write(self, vals) (line 337)
            Method::new("write", write),
            // def _write_after_hook(self, vals) — body `pass` (line 346)
            Method::new("_write_after_hook", _write_after_hook),
            // def _sync_field_names(self, res) (line 349)
            Method::new("_sync_field_names", super::channel_member_store::_sync_field_names),
            // def _store_sync_extra_fields(self, res) (line 361)
            Method::new("_store_sync_extra_fields", super::channel_member_store::_store_sync_extra_fields),
            // @api.ondelete(at_uninstall=False) (line 370)
            Method::new("_unlink_notify_channel_left", _unlink_notify_channel_left).ondelete(false),
            // def unlink(self) (line 394)
            Method::new("unlink", unlink),
            // def _bus_channels(self) (line 431)
            Method::new("_bus_channels", _bus_channels),
            // def _notify_typing(self, is_typing) (line 434)
            Method::new("_notify_typing", _notify_typing),
            // def _set_cron_for_unmute(self) (line 448)
            Method::new("_set_cron_for_unmute", _set_cron_for_unmute),
            // @api.model def _cleanup_expired_mutes(self) (line 453)
            Method::new("_cleanup_expired_mutes", _cleanup_expired_mutes).model(),
            // def _get_member_store_list(self) (line 461)
            Method::new("_get_member_store_list", _get_member_store_list),
            // the Store field-list builders (lines 472-538)
            Method::new("_store_avatar_card_fields", super::channel_member_store::_store_avatar_card_fields),
            Method::new("_store_guest_dynamic_fields", super::channel_member_store::_store_guest_dynamic_fields),
            Method::new("_store_partner_dynamic_fields", super::channel_member_store::_store_partner_dynamic_fields),
            Method::new("_store_persona_default_fields", super::channel_member_store::_store_persona_default_fields),
            Method::new("_store_identifying_fields", super::channel_member_store::_store_identifying_fields),
            Method::new("_store_persona", super::channel_member_store::_store_persona),
            Method::new("_store_seen_fields", super::channel_member_store::_store_seen_fields),
            Method::new("_store_member_fields", super::channel_member_store::_store_member_fields),
            // RTC (voice/video) section (discuss_channel_member.py:540+)
            Method::new("_rtc_join_call", super::channel_member_rtc::_rtc_join_call),
            Method::new("_join_sfu", super::channel_member_rtc::_join_sfu),
            Method::new("_get_recording_permissions", super::channel_member_rtc::_get_recording_permissions),
            Method::new("_get_rtc_server_info", super::channel_member_rtc::_get_rtc_server_info),
            Method::new("_rtc_leave_call", super::channel_member_rtc::_rtc_leave_call),
            Method::new("_rtc_sync_sessions", super::channel_member_rtc::_rtc_sync_sessions),
            Method::new("_get_rtc_invite_members_domain", super::channel_member_rtc::_get_rtc_invite_members_domain),
            Method::new("_rtc_invite_members", super::channel_member_rtc::_rtc_invite_members),
            Method::new("_mark_as_read", super::channel_member_rtc::_mark_as_read),
            Method::new("_set_last_seen_message", super::channel_member_rtc::_set_last_seen_message),
            Method::new("_set_new_message_separator", super::channel_member_rtc::_set_new_message_separator),
            Method::new("_get_html_link_title", super::channel_member_rtc::_get_html_link_title),
            Method::new("_get_member_html_link", super::channel_member_rtc::_get_member_html_link),
        ]
    }
}

method! {
    /// `_gc_unpin_outdated_sub_channels(self)` (discuss_channel_member.py:79),
    /// `@api.autovacuum`: unpin outdated sub-channels for members who left
    /// them two days ago and received nothing since.
    pub async fn _gc_unpin_outdated_sub_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `outdated_dt = fields.Datetime.now() - timedelta(days=2)`
        let outdated_dt = Value::Datetime(odoo_orm::fields_temporal::datetime_now() - chrono::Duration::days(2));
        recs.model("discuss.channel").call("flush_model", &[], &Object::new()).await?;
        recs.model("discuss.channel.member").call("flush_model", &[], &Object::new()).await?;
        recs.model("mail.message").call("flush_model", &[], &Object::new()).await?;
        recs.env().cr().execute_named(
            r#"
            SELECT member.id
              FROM discuss_channel_member member
              JOIN discuss_channel channel
                ON channel.id = member.channel_id
               AND channel.parent_channel_id IS NOT NULL
             WHERE (
                       member.unpin_dt IS NULL
                    OR member.last_interest_dt >= member.unpin_dt
                    OR channel.last_interest_dt >= member.unpin_dt
               )
               AND COALESCE(member.last_interest_dt, member.create_date) < %(outdated_dt)s
               AND COALESCE(channel.last_interest_dt, channel.create_date) < %(outdated_dt)s
               AND NOT EXISTS (
                   SELECT 1
                     FROM mail_message
                    WHERE mail_message.res_id = channel.id
                      AND mail_message.model = 'discuss.channel'
                      AND mail_message.id >= member.new_message_separator
                      AND mail_message.message_type NOT IN ('notification', 'user_notification')
               )
            "#,
            &vals! {"outdated_dt": outdated_dt},
        ).await?;
        let ids: Vec<i64> = recs
            .env()
            .cr()
            .fetchall()
            .await?
            .iter()
            .filter_map(|row| row.first().and_then(Value::as_i64))
            .collect();
        // Python: `self.env["discuss.channel.member"].search([("id", "in", [...])])`
        let members = recs
            .model("discuss.channel.member")
            .search(&Value::from_vec([leaf("id", "in", Value::from_vec(ids))]), 0, None, None)
            .await?;
        // Python: `members.unpin_dt = fields.Datetime.now()`
        let now = Value::Datetime(odoo_orm::fields_temporal::datetime_now());
        for member in members.iter() {
            member.set("unpin_dt", now.clone()).await?;
        }
        // Python: `for member, store in members._get_member_store_list():
        //     store.add(member.channel_id, {"close_chat_window": True})`
        todo!("TODO(port): discuss_channel_member.py:113 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

method! {
    /// `_contrains_no_public_member(self)` (discuss_channel_member.py:117),
    /// `@api.constrains('partner_id')`.
    pub async fn _contrains_no_public_member(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for member in recs.iter() {
            // Python: `if any(user._is_public() for user in member.partner_id.user_ids):`
            let users = member.recs("partner_id").await?.recs("user_ids").await?;
            for user in users.iter() {
                let is_public =
                    ret_value(user.call("_is_public", &[], &Object::new()).await?, "res.users._is_public")?;
                if is_public.is_truthy() {
                    return Err(OdooError::validation("Channel members cannot include public users."));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_channel_role_supported(self)` (discuss_channel_member.py:123),
    /// `@api.constrains("channel_role", "channel_id")`.
    pub async fn _check_channel_role_supported(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for member in recs.iter() {
            let channel_role = member.get("channel_role").await?;
            if channel_role.is_truthy() {
                let channel_type = member.recs("channel_id").await?.get("channel_type").await?;
                let channel_type = channel_type.to_string();
                if channel_type != "group" && channel_type != "channel" {
                    // Python: `_("The role '%(role_name)s' is not supported for the channel type
                    //             '%(channel_type)s'.", role_name=..., channel_type=...)`
                    return Err(OdooError::validation(format!(
                        "The role '{}' is not supported for the channel type '{}'.",
                        channel_role.to_string(),
                        channel_type,
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_unlink(self)` (discuss_channel_member.py:134).
    pub async fn _compute_can_unlink(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for member in recs.iter() {
            // Python: `member.can_unlink = member.has_access("unlink")`
            let can_unlink = member.has_access("unlink").await?;
            member.set("can_unlink", Value::from(can_unlink)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_constrains_rtc_inviting_session_id(self)` (discuss_channel_member.py:139),
    /// `@api.constrains("channel_id", "rtc_inviting_session_id")`.
    pub async fn _constrains_rtc_inviting_session_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for member in recs.iter() {
            // sudo: discuss.channel.rtc.session - reading its channel to validate is acceptable
            let inviting = member.recs("rtc_inviting_session_id").await?;
            if !inviting.is_empty() {
                let inviting_channel = inviting.sudo(true).recs("channel_id").await?;
                let member_channel = member.recs("channel_id").await?;
                // Python: `member.rtc_inviting_session_id.sudo().channel_id != member.channel_id`
                if !records_ids_eq(&inviting_channel, &member_channel) {
                    return Err(OdooError::validation(
                        "The call invitation must belong to the member's channel.",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_self(self)` (discuss_channel_member.py:149),
    /// `@api.depends_context("uid", "guest")`.
    pub async fn _compute_is_self(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        // Python: `user, guest = self.env["res.users"]._get_current_persona()` — the
        // port of the method returns `(model_name, [ids])` pairs (contract §14).
        let persona = ret_value(
            recs.model("res.users").call("_get_current_persona", &[], &Object::new()).await?,
            "res.users._get_current_persona",
        )?;
        let (user_ids, guest_ids) = match persona.as_slice() {
            Some([_, user_part, _, guest_part]) => (user_part.clone(), guest_part.clone()),
            _ => return Err(OdooError::internal("_get_current_persona did not return a pair")),
        };
        let user = recs.model("res.users").browse(ids_of_value(&user_ids));
        let guest = recs.model("mail.guest").browse(ids_of_value(&guest_ids));
        for member in recs.iter() {
            member.set("is_self", Value::Bool(false)).await?;
        }
        for member in recs.iter() {
            if !user.is_empty() && records_ids_eq(&member.recs("partner_id").await?, &user.recs("partner_id").await?) {
                member.set("is_self", Value::Bool(true)).await?;
            }
            if !guest.is_empty() && records_ids_eq(&member.recs("guest_id").await?, &guest) {
                member.set("is_self", Value::Bool(true)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_is_self(self, operator, operand)` (discuss_channel_member.py:160).
    pub async fn _search_is_self(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _operand: Option<Value> = p.opt("operand")?;
        p.done()?;
        if operator != "in" {
            // Python: `return NotImplemented` — the domain machinery treats the
            // failure of the search method as the fallback signal
            return Err(OdooError::internal("NotImplementedError: _search_is_self"));
        }
        let persona = ret_value(
            recs.model("res.users").call("_get_current_persona", &[], &Object::new()).await?,
            "res.users._get_current_persona",
        )?;
        let (user_ids, guest_ids) = match persona.as_slice() {
            Some([_, user_part, _, guest_part]) => (user_part.clone(), guest_part.clone()),
            _ => return Err(OdooError::internal("_get_current_persona did not return a pair")),
        };
        let user = recs.model("res.users").browse(ids_of_value(&user_ids));
        let guest = recs.model("mail.guest").browse(ids_of_value(&guest_ids));
        // Python: `domain_partner = Domain("partner_id", "=", user.partner_id.id) if user else Domain.FALSE`
        let domain_partner = if user.is_empty() {
            odoo_orm::domains::Domain::false_()
        } else {
            let partner_id = db_id(&user.recs("partner_id").await?.id()?)?;
            odoo_orm::domains::Domain::condition("partner_id", "=", Value::Int(partner_id))
        };
        // Python: `domain_guest = Domain("guest_id", "=", guest.id) if guest else Domain.FALSE`
        let domain_guest = if guest.is_empty() {
            odoo_orm::domains::Domain::false_()
        } else {
            let guest_id = db_id(&guest.id()?)?;
            odoo_orm::domains::Domain::condition("guest_id", "=", Value::Int(guest_id))
        };
        // Python: `return domain_partner | domain_guest`
        Ok(Ret::Value(domain_value(&domain_partner.or_(domain_guest))))
    }
}

method! {
    /// `_search_is_pinned(self, operator, operand)` (discuss_channel_member.py:168).
    pub async fn _search_is_pinned(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _operand: Option<Value> = p.opt("operand")?;
        p.done()?;
        if operator != "in" {
            // Python: `return NotImplemented`
            return Err(OdooError::internal("NotImplementedError: _search_is_pinned"));
        }
        // Python: `def custom_pinned(table): return SQL(...)`
        let custom_pinned: odoo_orm::domains::CustomSql = Arc::new(|table: &TableSQL| {
            Box::pin(async move {
                let unpin = table.get("unpin_dt")?;
                let last_interest = table.get("last_interest_dt")?;
                // Python: `channel_last_interest=table.channel_id.last_interest_dt` — a path,
                // the comodel is joined for it
                let channel_last_interest = table.get_path_sql("channel_id.last_interest_dt").await?;
                SQL::format(
                    "(%s IS NULL
                    OR %s >= %s
                    OR %s >= %s
                )",
                    [
                        SqlArg::Sql(unpin.clone()),
                        SqlArg::Sql(last_interest),
                        SqlArg::Sql(unpin.clone()),
                        SqlArg::Sql(channel_last_interest),
                        SqlArg::Sql(unpin),
                    ],
                )
            })
        });
        // Python: `return Domain.custom(to_sql=custom_pinned)`
        let domain = odoo_orm::domains::Domain::custom(Some(custom_pinned), None, None)?;
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_compute_message_unread(self)` (discuss_channel_member.py:186),
    /// `@api.depends("channel_id.message_ids", "new_message_separator")`.
    pub async fn _compute_message_unread(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ids = recs.int_ids()?;
        if !ids.is_empty() {
            recs.model("mail.message").call("flush_model", &[], &Object::new()).await?;
            recs.flush_recordset(Some(&["channel_id", "new_message_separator"])).await?;
            let subtype_id = ret_value(
                recs.model("ir.model.data")
                    .call("_xmlid_to_res_id", &[v!("mail.mt_important_notification")], &Object::new())
                    .await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
            recs.env().cr().execute_named(
                r#"
                     SELECT count(mail_message.id) AS count,
                            discuss_channel_member.id
                       FROM mail_message
                 INNER JOIN discuss_channel_member
                         ON discuss_channel_member.channel_id = mail_message.res_id
                      WHERE mail_message.model = 'discuss.channel'
                        AND mail_message.message_type != 'user_notification'
                        AND (
                            mail_message.message_type != 'notification'
                            OR mail_message.subtype_id = %(subtype_id)s
                        )
                        AND mail_message.id >= discuss_channel_member.new_message_separator
                        AND discuss_channel_member.id IN %(ids)s
                   GROUP BY discuss_channel_member.id
            "#,
                &vals! {
                    "ids": Value::Tuple(ids.iter().map(|id| Value::Int(*id)).collect()),
                    "subtype_id": subtype_id,
                },
            ).await?;
            // Python: `unread_counter_by_member = {res['id']: res['count'] for res in self.env.cr.dictfetchall()}`
            let mut unread_counter_by_member: HashMap<i64, Value> = HashMap::new();
            for row in recs.env().cr().dictfetchall().await? {
                if let Some(id) = row.get("id").and_then(Value::as_i64) {
                    unread_counter_by_member.insert(id, row.get("count").cloned().unwrap_or(Value::Null));
                }
            }
            for member in recs.iter() {
                // Python: `member.message_unread_counter = unread_counter_by_member.get(member.id)`
                let id = db_id(&member.id()?)?;
                member
                    .set("message_unread_counter", unread_counter_by_member.get(&id).cloned().unwrap_or(Value::Null))
                    .await?;
            }
        } else {
            // Python: `self.message_unread_counter = 0` (a no-op on an empty recordset)
            for member in recs.iter() {
                member.set("message_unread_counter", Value::Int(0)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_unread(self)` (discuss_channel_member.py:213),
    /// `@api.depends("message_unread_counter")`.
    pub async fn _compute_is_unread(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for member in recs.iter() {
            // Python: `member.is_unread = member.message_unread_counter > 0`
            let counter = member.get("message_unread_counter").await?;
            let is_unread = counter.py_cmp(&Value::Int(0)) == Some(std::cmp::Ordering::Greater);
            member.set("is_unread", Value::Bool(is_unread)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_is_unread(self, table)` (discuss_channel_member.py:217): the
    /// SQL term computing `is_unread` in database (the `compute_sql` hook of the
    /// field; the table travels as a token).
    pub async fn _compute_sql_is_unread(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table_value: Value = p.get("table", Value::Null)?;
        p.done()?;
        let table = TableSQL::from_token(&table_value)?;
        let channel_id = table.get("channel_id")?;
        let separator = table.get("new_message_separator")?;
        let subtype_id = ret_value(
            recs.model("ir.model.data")
                .call("_xmlid_to_res_id", &[v!("mail.mt_important_notification")], &Object::new())
                .await?,
            "ir.model.data._xmlid_to_res_id",
        )?;
        let sql = SQL::format(
            r#"
            EXISTS (
                SELECT 1
                  FROM mail_message
                 WHERE mail_message.model = 'discuss.channel'
                   AND mail_message.res_id = %s
                    AND mail_message.message_type != 'user_notification'
                    AND (
                        mail_message.message_type != 'notification'
                        OR mail_message.subtype_id = %s
                    )
                   AND mail_message.id >= %s
            )
            "#,
            [SqlArg::Sql(channel_id), SqlArg::Value(subtype_id), SqlArg::Sql(separator)],
        )?;
        let (text, params) = sql.sql_tuple();
        Ok(Ret::Value(v!([text, v!(params)])))
    }
}

method! {
    /// `_compute_display_name(self)` (discuss_channel_member.py:238),
    /// `@api.depends("partner_id.name", "guest_id.name", "channel_id.display_name")`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for member in recs.iter() {
            // Python: `member_name = member.partner_id.name or member.guest_id.name`
            let partner_name = or_false(&member.recs("partner_id").await?.get("name").await?);
            let guest_name = or_false(&member.recs("guest_id").await?.get("name").await?);
            let member_name = if partner_name.is_truthy() { partner_name } else { guest_name };
            // Python: `member.display_name = _("“%(member_name)s” in “%(channel_name)s”", ...)`
            let channel_name = member.recs("channel_id").await?.get("display_name").await?;
            member
                .set(
                    "display_name",
                    v!(format!("“{}” in “{}”", member_name.to_string(), channel_name.to_string())),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_pinned(self)` (discuss_channel_member.py:247),
    /// `@api.depends("last_interest_dt", "unpin_dt", "channel_id.last_interest_dt")`.
    pub async fn _compute_is_pinned(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for member in recs.iter() {
            let unpin_dt = member.get("unpin_dt").await?;
            // Python: `not member.unpin_dt or (member.last_interest_dt and
            //          member.last_interest_dt >= member.unpin_dt) or
            //          (member.channel_id.last_interest_dt and
            //          member.channel_id.last_interest_dt >= member.unpin_dt)`
            let last_interest_dt = member.get("last_interest_dt").await?;
            let channel_last_interest_dt = member.recs("channel_id").await?.get("last_interest_dt").await?;
            let at_least_unpin = |dt: &Value| -> bool {
                dt.is_truthy() && matches!(dt.py_cmp(&unpin_dt), Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal))
            };
            let is_pinned = !unpin_dt.is_truthy() || at_least_unpin(&last_interest_dt) || at_least_unpin(&channel_last_interest_dt);
            member.set("is_pinned", Value::Bool(is_pinned)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_load_records_create(self, vals_list)` (discuss_channel_member.py:269),
    /// `@api.model`: a data member loses its xmlid when its partner leaves the
    /// channel — reuse the member created by joining again (module data only,
    /// imports must still report duplicates).
    pub async fn _load_records_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_items = vals_list_value
            .as_slice()
            .ok_or_else(|| OdooError::internal("_load_records_create() expects a list of dicts"))?
            .to_vec();
        // Python: `if not self.env.context.get("install_mode"): return super()._load_records_create(vals_list)`
        if !recs.env().context().get("install_mode").is_some_and(Value::is_truthy) {
            return cx.call_super(recs, &[Value::from_vec(vals_items)], kwargs).await;
        }
        // Python: `existing = {}` — index -> member
        let mut existing: HashMap<usize, Records> = HashMap::new();
        for (index, vals) in vals_items.iter().enumerate() {
            if vals.get("channel_id").is_some_and(Value::is_truthy) && vals.get("partner_id").is_some_and(Value::is_truthy) {
                // Python: `member = self.search([("channel_id", "=", vals["channel_id"]),
                //                                ("partner_id", "=", vals["partner_id"])], limit=1)`
                let domain = Value::from_vec([
                    leaf("channel_id", "=", vals.get("channel_id").cloned().unwrap_or(null)),
                    leaf("partner_id", "=", vals.get("partner_id").cloned().unwrap_or(null)),
                ]);
                let member = recs.search(&domain, 0, Some(1), None).await?;
                if !member.is_empty() {
                    existing.insert(index, member);
                }
            }
        }
        // Python: `new_members = iter(super()._load_records_create(
        //     [vals for index, vals in enumerate(vals_list) if index not in existing]))`
        let filtered: Vec<Object> = vals_items
            .iter()
            .enumerate()
            .filter(|(index, _)| !existing.contains_key(index))
            .map(|(_, vals)| Object::from_value(vals))
            .collect::<OdooResult<Vec<_>>>()?;
        let super_ret = cx.call_super(recs, &[Value::from_vec(filtered)], kwargs).await?;
        let new_members = ret_records(super_ret, recs, "super()._load_records_create")?;
        let mut new_member_ids = new_members.ids().iter().cloned();
        // Python: `self.browse([existing[index].id if index in existing else next(new_members).id
        //                     for index in range(len(vals_list))])`
        let mut ids: Vec<Id> = Vec::with_capacity(vals_items.len());
        for index in 0..vals_items.len() {
            match existing.get(&index) {
                Some(member) => ids.push(member.ids()[0].clone()),
                None => ids.push(
                    new_member_ids
                        .next()
                        .ok_or_else(|| OdooError::internal("_load_records_create: not enough created members"))?,
                ),
            }
        }
        Ok(Ret::Records(recs.browse(ids)))
    }
}

method! {
    /// `create(self, vals_list)` (discuss_channel_member.py:292),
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
        // Python: `if self.env.context.get("mail_create_bypass_create_check")
        //          is self._bypass_create_check: self = self.sudo()` — the sentinel
        // travels through the context as the `BYPASS_CREATE_CHECK` string (a
        // `Value` cannot carry object identity).
        let mut current = recs.clone();
        if recs.env().context().get("mail_create_bypass_create_check")
            == Some(&Value::from(super::BYPASS_CREATE_CHECK))
        {
            current = current.sudo(true);
        }
        for vals in &vals_list {
            if !vals.contains_key("channel_id") {
                return Err(OdooError::user(
                    "It appears you're trying to create a channel member, but it seems like you forgot to specify the related channel. \
                     To move forward, please make sure to provide the necessary channel information.",
                ));
            }
            let channel = current
                .model("discuss.channel")
                .browse(ids_of_value(vals.get("channel_id").unwrap_or(&null)));
            let partner = current
                .model("res.partner")
                .browse(ids_of_value(vals.get("partner_id").unwrap_or(&null)));
            let guest = current
                .model("mail.guest")
                .browse(ids_of_value(vals.get("guest_id").unwrap_or(&null)));
            let channel_type = channel.get("channel_type").await?;
            if channel_type == v!("chat") {
                // Python: `channel._member_indices(partner, guest)` — the recordsets
                // travel as ids (contract §13)
                let member_indices = ret_value(
                    channel
                        .call(
                            "_member_indices",
                            &[rec_ids_value(&partner)?, rec_ids_value(&guest)?],
                            &Object::new(),
                        )
                        .await?,
                    "discuss.channel._member_indices",
                )?
                .to_string();
                // Python: `not in channel.member_indices.split(",")`
                let channel_indices = channel.get("member_indices").await?.to_string();
                if !channel_indices.split(',').any(|part| part == &member_indices) {
                    return Err(OdooError::user(
                        "Adding more members to this chat isn't possible; it's designed for just two people.",
                    ));
                }
            }
        }
        // Python: `name_members_by_channel = {channel: channel.channel_name_member_ids
        //          for channel in self.env["discuss.channel"].browse(
        //              {vals["channel_id"] for vals in vals_list})}`
        let mut channel_ids: Vec<i64> = Vec::new();
        for vals in &vals_list {
            if let Some(id) = vals.get("channel_id").and_then(Value::as_i64) {
                if !channel_ids.contains(&id) {
                    channel_ids.push(id);
                }
            }
        }
        let mut name_members_by_channel: Vec<(Records, Records)> = Vec::new();
        for channel in current.model("discuss.channel").browse(channel_ids).iter() {
            let members = channel.recs("channel_name_member_ids").await?;
            name_members_by_channel.push((channel.clone(), members));
        }
        // Python: `res = super().create(vals_list)`
        let vals_arg = Value::from_vec(vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>());
        let res = ret_records(cx.call_super(&current, &[vals_arg], kwargs).await?, &current, "super().create")?;
        // help the ORM to detect changes
        // Python: `res.partner_id.invalidate_recordset(["channel_ids"])`
        res.mapped_recs("partner_id").await?.invalidate_recordset(Some(&["channel_ids"]), false).await?;
        res.mapped_recs("guest_id").await?.invalidate_recordset(Some(&["channel_ids"]), false).await?;
        // Always link members to parent channels as well. Member list should be
        // kept in sync.
        for member in res.iter() {
            // Python: `if parent := member.channel_id.parent_channel_id:`
            let parent = member.recs("channel_id").await?.recs("parent_channel_id").await?;
            if !parent.is_empty() {
                // Python: `parent._add_members(partners=member.partner_id, guests=member.guest_id)`
                let mut call_kwargs = Object::new();
                call_kwargs.insert("partners".to_string(), rec_ids_value(&member.recs("partner_id").await?)?);
                call_kwargs.insert("guests".to_string(), rec_ids_value(&member.recs("guest_id").await?)?);
                parent.call("_add_members", &[], &call_kwargs).await?;
            }
        }
        for (channel, members) in &name_members_by_channel {
            // Python: `if channel.channel_name_member_ids == members: continue`
            if records_ids_eq(&channel.recs("channel_name_member_ids").await?, members) {
                continue;
            }
            // Python: `Store(bus_channel=channel).add(channel, lambda res: res.many(
            //     "channel_name_member_ids", "_store_member_fields", sort="id"))`
            todo!("TODO(port): discuss_channel_member.py:331 uses mail.tools.discuss.Store (mail tools unit)")
        }
        Ok(Ret::Records(res))
    }
}

method! {
    /// `write(self, vals)` (discuss_channel_member.py:337).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        for channel_member in recs.iter() {
            for field_name in ["channel_id", "partner_id", "guest_id"] {
                if let Some(vals_value) = vals.get(field_name) {
                    // Python: `vals[field_name] != channel_member[field_name].id` — the
                    // `.id` of an empty recordset is `None` (the cache keeps `False`)
                    let field_value = channel_member.get(field_name).await?;
                    let current_id = if field_value.is_truthy() { field_value.clone() } else { Value::Null };
                    if !vals_value.py_eq(&current_id) {
                        return Err(OdooError::access(format!("You can not write on {field_name}.")));
                    }
                }
            }
        }
        // Python: `res = super().write(vals)`
        cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;
        // Python: `self._write_after_hook(vals)` — dispatched by name so the
        // overrides of the later units run
        recs.call("_write_after_hook", &[Value::Object(vals)], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_write_after_hook(self, vals)` (discuss_channel_member.py:346): hook
    /// called after a write operation, including parent and children calls —
    /// the body of the Python method is `pass`.
    pub async fn _write_after_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_notify_channel_left(self)` (discuss_channel_member.py:371),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_notify_channel_left(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `close_chat_window = self.env.context.get("close_chat_window", True)`
        let close_chat_window = recs.env().context().get("close_chat_window").is_none_or(Value::is_truthy);
        // Python: `post_leave_message = self.env.context.get("post_leave_message") is POST_LEAVE_MESSAGE`
        // — the sentinel travels as the `POST_LEAVE_MESSAGE` string
        let post_leave_message = recs.env().context().get("post_leave_message") == Some(&Value::from(super::POST_LEAVE_MESSAGE));
        for member in recs.iter() {
            let channel = member.recs("channel_id").await?;
            // sudo: discuss.channel - removing followers of a member that was allowed to be removed
            // Python: `channel.sudo().message_unsubscribe(member.partner_id.ids)`
            channel
                .sudo(true)
                .call("message_unsubscribe", &[Value::from_vec(ids_value_list(&member.recs("partner_id").await?)?)], &Object::new())
                .await?;
            if close_chat_window {
                // Python: `for bus_channel in member._bus_channels(): custom_store = Store(bus_channel=bus_channel);
                //          custom_store.add(channel, {"close_chat_window": True, "isLocallyPinned": False})`
                todo!("TODO(port): discuss_channel_member.py:380 uses mail.tools.discuss.Store (mail tools unit)")
            }
            let channel_type = channel.get("channel_type").await?;
            if channel_type != v!("channel") && post_leave_message {
                // Python: `notification = Markup('<div class="o_mail_notification"
                //          data-oe-type="channel-left">%s</div>') % self.env._("left the channel")`
                let notification = "<div class=\"o_mail_notification\" data-oe-type=\"channel-left\">left the channel</div>";
                // sudo: mail.message - post as sudo since the user just unsubscribed from the channel
                let mut call_kwargs = Object::new();
                call_kwargs.insert("body".to_string(), Value::from(notification));
                call_kwargs.insert("message_type".to_string(), v!("notification"));
                call_kwargs.insert("subtype_xmlid".to_string(), v!("mail.mt_comment"));
                call_kwargs.insert(
                    "author_id".to_string(),
                    rec_ids_value(&member.recs("partner_id").await?)?,
                );
                channel.sudo(true).call("message_post", &[], &call_kwargs).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `unlink(self)` (discuss_channel_member.py:394).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // sudo: discuss.channel.rtc.session - cascade unlink of sessions for self member
        // Python: `self.sudo().rtc_session_ids.unlink()`  # ensure unlink overrides are applied
        recs.sudo(true).recs("rtc_session_ids").await?.unlink().await?;
        // always unlink members of sub-channels as well
        if !recs.is_empty() {
            let mut domains: Vec<odoo_orm::domains::Domain> = Vec::new();
            for member in recs.iter() {
                // Python: `member.channel_id.sub_channel_ids.ids`
                let sub_channel_ids = member
                    .recs("channel_id")
                    .await?
                    .recs("sub_channel_ids")
                    .await?
                    .int_ids()?;
                domains.push(odoo_orm::domains::Domain::new_internal(&Value::from_vec([
                    leaf("partner_id", "=", rec_ids_value(&member.recs("partner_id").await?)?),
                    leaf("guest_id", "=", rec_ids_value(&member.recs("guest_id").await?)?),
                    leaf("channel_id", "in", Value::from_vec(sub_channel_ids.into_iter().map(Value::Int).collect::<Vec<_>>())),
                ]))?);
            }
            // Python: `self.env["discuss.channel.member"].search_fetch(
            //     Domain("id", "not in", self.ids) & Domain.OR(domains)).unlink()`
            let self_ids = Value::from_vec(recs.ids().iter().filter_map(|id| id.as_i64()).map(Value::Int).collect::<Vec<_>>());
            let domain = odoo_orm::domains::Domain::condition("id", "not in", self_ids)
                .and_(odoo_orm::domains::Domain::or_all(domains));
            recs
                .model("discuss.channel.member")
                .search_fetch(&domain_value(&domain), None, 0, None, None)
                .await?
                .unlink()
                .await?;
        }
        // sudo - discuss.channel: allowed to access channels to update member-based naming
        // Python: `name_members_by_channel = {channel: channel.channel_name_member_ids
        //          for channel in self.channel_id}`
        let mut name_members_by_channel: Vec<(Records, Records)> = Vec::new();
        for channel in recs.recs("channel_id").await?.iter() {
            let members = channel.recs("channel_name_member_ids").await?;
            name_members_by_channel.push((channel.clone(), members));
        }
        // Python: `members_by_channel = self.grouped('channel_id')`
        let members_by_channel = recs.grouped_field("channel_id").await?;
        // Python: `res = super().unlink()`
        let res = cx.call_super(recs, args, kwargs).await?;
        // Python: `stores = Store.Stores()`; for channel, members in name_members_by_channel.items():
        //     channel_sudo = channel.sudo()
        //     if channel_sudo.channel_name_member_ids == members: continue
        //     stores[channel].add(channel_sudo, lambda res: res.many(
        //         "channel_name_member_ids", "_store_member_fields", sort="id"))
        for (channel, members) in &name_members_by_channel {
            // sudo - discuss.channel: updating channel names according to members is allowed,
            // even after the member left the channel.
            let channel_sudo = channel.sudo(true);
            if records_ids_eq(&channel_sudo.recs("channel_name_member_ids").await?, members) {
                continue;
            }
            todo!("TODO(port): discuss_channel_member.py:423 uses mail.tools.discuss.Store.Stores (mail tools unit)");
        }
        // Python: `for channel, members in members_by_channel.items():
        //     stores[channel].delete(members).add(channel, ["member_count"])`
        for (_channel_value, members) in members_by_channel.values() {
            let _ = members;
            todo!("TODO(port): discuss_channel_member.py:428 uses mail.tools.discuss.Store.Stores (mail tools unit)");
        }
        Ok(res)
    }
}

method! {
    /// `_bus_channels(self)` (discuss_channel_member.py:431).
    pub async fn _bus_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `return self.partner_id._bus_channels() or self.guest_id._bus_channels()`
        let partner_channels = ret_value(
            recs.recs("partner_id").await?.call("_bus_channels", &[], &Object::new()).await?,
            "res.partner._bus_channels",
        )?;
        if partner_channels.is_truthy() {
            return Ok(Ret::Value(partner_channels));
        }
        Ok(Ret::Value(ret_value(
            recs.recs("guest_id").await?.call("_bus_channels", &[], &Object::new()).await?,
            "mail.guest._bus_channels",
        )?))
    }
}

method! {
    /// `_notify_typing(self, is_typing)` (discuss_channel_member.py:434):
    /// broadcast the typing notification to channel members.
    ///
    /// :param is_typing: (boolean) tells whether the members are typing or not
    pub async fn _notify_typing(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _is_typing: Value = p.get("is_typing", Value::Bool(false))?;
        p.done()?;
        // Python: `for member in self: Store(bus_channel=member.channel_id).add(member, lambda res: (
        //     res.from_method("_store_member_fields"), res.attr("isTyping", is_typing),
        //     res.attr("is_typing_dt", fields.Datetime.now())))`
        todo!("TODO(port): discuss_channel_member.py:438 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

method! {
    /// `_set_cron_for_unmute(self)` (discuss_channel_member.py:448).
    pub async fn _set_cron_for_unmute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for member in recs.iter() {
            let mute_until_dt = member.get("mute_until_dt").await?;
            // Python: `if member.mute_until_dt and member.mute_until_dt != datetime.max:`
            if mute_until_dt.is_truthy() && !mute_until_dt.py_eq(&Value::Datetime(chrono::NaiveDateTime::MAX)) {
                // Python: `self.env.ref("mail.ir_cron_discuss_channel_member_unmute")._trigger(member.mute_until_dt)`
                let Some(cron) = recs.env().ref_("mail.ir_cron_discuss_channel_member_unmute", true).await? else {
                    return Err(OdooError::internal("mail.ir_cron_discuss_channel_member_unmute not found"));
                };
                cron.call("_trigger", &[mute_until_dt], &Object::new()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_cleanup_expired_mutes(self)` (discuss_channel_member.py:454), `@api.model`:
    /// cron job for cleanup expired unmute by resetting mute_until_dt.
    pub async fn _cleanup_expired_mutes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `members = self.search([("mute_until_dt", "<=", fields.Datetime.now())])`
        let now = Value::Datetime(odoo_orm::fields_temporal::datetime_now());
        let members = recs
            .search(&Value::from_vec([leaf("mute_until_dt", "<=", now)]), 0, None, None)
            .await?;
        // Python: `members.write({"mute_until_dt": False})`
        let mut write_vals = Object::new();
        write_vals.insert("mute_until_dt".to_string(), Value::Bool(false));
        members.write(write_vals).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_member_store_list(self)` (discuss_channel_member.py:461): returns
    /// the list of (member, store) combinations. This is necessary because
    /// members are currently linked to partners, which can have multiple users.
    pub async fn _get_member_store_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `stores = Store.Stores(); return [(member, stores[bus_channel])
        //          for member in self for bus_channel in member._bus_channels()]`
        todo!("TODO(port): discuss_channel_member.py:464 uses mail.tools.discuss.Store.Stores (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::decorators::OndeleteFlag;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::{ComputeSqlSpec, FieldArgs, GroupsSpec, MethodSpec};
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;
    use odoo_orm::table_objects::TableObjectKind;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = DiscussChannelMember;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("discuss.channel.member"));
        assert_eq!(meta.description.as_deref(), Some("Channel Member"));
        assert_eq!(
            meta.inherit,
            vec!["bus.listener.mixin".to_string(), "bus.sync.mixin".to_string()]
        );
        assert_eq!(
            meta.rec_names_search.as_deref(),
            Some(&["channel_id".to_string(), "partner_id".to_string(), "guest_id".to_string()][..])
        );
        // `_partner_or_guest_exists = models.Constraint(...)`
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "partner_or_guest_exists");
        assert_eq!(
            constraint.definition,
            "CHECK((partner_id IS NOT NULL AND guest_id IS NULL) OR (partner_id IS NULL AND guest_id IS NOT NULL))"
        );
        assert_eq!(constraint.message, "A channel member must be a partner or a guest.");
        // the two `models.Index` and the two `models.UniqueIndex`
        let indexes: Vec<&str> = meta.indexes.iter().map(|index| index.name.as_str()).collect();
        assert_eq!(indexes, vec!["channel_id_id_idx", "seen_message_id_idx", "partner_unique", "guest_unique"]);
        let TableObjectKind::Index { unique, definition } = &meta.indexes[2].kind else {
            panic!("partner_unique is an index");
        };
        assert!(unique);
        assert_eq!(definition, "(channel_id, partner_id) WHERE partner_id IS NOT NULL");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = DiscussChannelMember.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "partner_id",
                "guest_id",
                "is_self",
                "can_unlink",
                "channel_id",
                "channel_role",
                "is_favorite",
                "seen_message_id",
                "new_message_separator",
                "message_unread_counter",
                "is_unread",
                "custom_notifications",
                "invitation_sent_dt",
                "mute_until_dt",
                "is_pinned",
                "unpin_dt",
                "last_interest_dt",
                "last_seen_dt",
                "rtc_session_ids",
                "rtc_inviting_session_id",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // channel_id: Many2one('discuss.channel', required=True, bypass_search_access=True)
        let channel_id = field("channel_id");
        assert_eq!(channel_id.comodel(), Some("discuss.channel"));
        assert_eq!(channel_id.required, Some(true));
        let FieldArgs::Many2one { bypass_search_access, .. } = &channel_id.args else {
            panic!("channel_id is a many2one");
        };
        assert_eq!(*bypass_search_access, Some(true));
        // channel_role: Selection(..., groups='base.group_system')
        let channel_role = field("channel_role");
        assert_eq!(channel_role.ty, FieldType::Selection);
        assert_eq!(
            channel_role.groups.as_ref().map(|g| match g {
                GroupsSpec::XmlIds(xmlids) => xmlids.as_str(),
                GroupsSpec::Method(_) => "",
            }),
            Some("base.group_system"),
        );
        // seen_message_id: Many2one('mail.message', index="btree_not_null")
        let seen_message_id = field("seen_message_id");
        assert_eq!(seen_message_id.comodel(), Some("mail.message"));
        assert_eq!(seen_message_id.index, Some(IndexSpec::BTreeNotNull));
        // new_message_separator: Integer(default=0, required=True)
        let new_message_separator = field("new_message_separator");
        assert_eq!(new_message_separator.ty, FieldType::Integer);
        assert_eq!(new_message_separator.required, Some(true));
        // message_unread_counter: compute_sudo=True
        let message_unread_counter = field("message_unread_counter");
        assert_eq!(message_unread_counter.compute_sudo, Some(true));
        // is_unread: compute + compute_sql + compute_sudo
        let is_unread = field("is_unread");
        assert_eq!(is_unread.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_is_unread"));
        assert_eq!(
            is_unread.compute_sql.as_ref().map(|spec| match spec {
                ComputeSqlSpec::Name(name) => *name,
                ComputeSqlSpec::Closure(_) => "",
            }),
            Some("_compute_sql_is_unread"),
        );
        // is_self / is_pinned: compute + search
        for (name, search) in [("is_self", "_search_is_self"), ("is_pinned", "_search_is_pinned")] {
            let field = field(name);
            assert_eq!(field.search.as_ref().and_then(|s| s.as_name()), Some(search), "{name}");
        }
        // rtc_session_ids: One2many('discuss.channel.rtc.session', 'channel_member_id')
        let rtc_session_ids = field("rtc_session_ids");
        assert_eq!(rtc_session_ids.comodel(), Some("discuss.channel.rtc.session"));
        let FieldArgs::One2many { inverse_name, .. } = &rtc_session_ids.args else {
            panic!("rtc_session_ids is a one2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("channel_member_id"));
        // rtc_inviting_session_id: Many2one('discuss.channel.rtc.session')
        assert_eq!(
            field("rtc_inviting_session_id").comodel(),
            Some("discuss.channel.rtc.session")
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = DiscussChannelMember.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_gc_unpin_outdated_sub_channels",
                "_contrains_no_public_member",
                "_check_channel_role_supported",
                "_compute_can_unlink",
                "_constrains_rtc_inviting_session_id",
                "_compute_is_self",
                "_search_is_self",
                "_search_is_pinned",
                "_compute_message_unread",
                "_compute_is_unread",
                "_compute_sql_is_unread",
                "_compute_display_name",
                "_compute_is_pinned",
                "_load_records_create",
                "create",
                "write",
                "_write_after_hook",
                "_sync_field_names",
                "_store_sync_extra_fields",
                "_unlink_notify_channel_left",
                "unlink",
                "_bus_channels",
                "_notify_typing",
                "_set_cron_for_unmute",
                "_cleanup_expired_mutes",
                "_get_member_store_list",
                "_store_avatar_card_fields",
                "_store_guest_dynamic_fields",
                "_store_partner_dynamic_fields",
                "_store_persona_default_fields",
                "_store_identifying_fields",
                "_store_persona",
                "_store_seen_fields",
                "_store_member_fields",
                "_rtc_join_call",
                "_join_sfu",
                "_get_recording_permissions",
                "_get_rtc_server_info",
                "_rtc_leave_call",
                "_rtc_sync_sessions",
                "_get_rtc_invite_members_domain",
                "_rtc_invite_members",
                "_mark_as_read",
                "_set_last_seen_message",
                "_set_new_message_separator",
                "_get_html_link_title",
                "_get_member_html_link",
            ]
        );
        let flags_of = |name: &str| {
            methods
                .iter()
                .find(|m| m.name == name)
                .map(|m| m.flags.clone())
                .unwrap()
        };
        // @api.autovacuum
        assert!(flags_of("_gc_unpin_outdated_sub_channels").autovacuum);
        // @api.constrains
        assert_eq!(flags_of("_contrains_no_public_member").constrains, vec!["partner_id"]);
        assert_eq!(
            flags_of("_check_channel_role_supported").constrains,
            vec!["channel_role", "channel_id"]
        );
        assert_eq!(
            flags_of("_constrains_rtc_inviting_session_id").constrains,
            vec!["channel_id", "rtc_inviting_session_id"]
        );
        // @api.depends_context("uid", "guest")
        assert_eq!(flags_of("_compute_is_self").depends_context, vec!["uid", "guest"]);
        // @api.depends
        assert_eq!(
            flags_of("_compute_message_unread").depends,
            vec!["channel_id.message_ids", "new_message_separator"]
        );
        assert_eq!(flags_of("_compute_is_unread").depends, vec!["message_unread_counter"]);
        assert_eq!(
            flags_of("_compute_display_name").depends,
            vec!["partner_id.name", "guest_id.name", "channel_id.display_name"]
        );
        assert_eq!(
            flags_of("_compute_is_pinned").depends,
            vec!["last_interest_dt", "unpin_dt", "channel_id.last_interest_dt"]
        );
        // @api.model / @api.model_create_multi / @api.ondelete(at_uninstall=False)
        assert!(flags_of("_load_records_create").model);
        let create = flags_of("create");
        assert!(create.create_multi && create.model);
        assert_eq!(flags_of("_unlink_notify_channel_left").ondelete, Some(OndeleteFlag { at_uninstall: false }));
        assert!(flags_of("_cleanup_expired_mutes").model);
    }

    /// An empty `discuss.channel.member` recordset over a bare registry.
    pub(crate) fn test_member_recs() -> Records {
        let mut registry = Registry::init("discuss_channel_member", Vec::new());
        let mut class = ModelClass::new("discuss.channel.member", DiscussChannelMember.meta());
        // the `id` column is a BaseModel field, not one of the class fields
        class.fields.insert("id".to_string(), FieldDef::id());
        for field in DiscussChannelMember.fields() {
            let mut field = field;
            field.setup_attrs("discuss.channel.member", &field.name.clone());
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("discuss.channel.member", Arc::new(class));
        Environment::null_cursor(Arc::new(registry)).model("discuss.channel.member")
    }

    /// The `MethodFn` of a registered method.
    pub(crate) fn method_fn(name: &str) -> odoo_orm::method::MethodFn {
        DiscussChannelMember
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    /// `Method::new(name, f)` flags for the method-shape tests.
    pub(crate) fn default_flags() -> MethodFlags {
        MethodFlags::default()
    }

    #[tokio::test]
    async fn test_default_last_interest_dt_is_one_second_ago() {
        // `default=lambda self: fields.Datetime.now() - timedelta(seconds=1)`
        let field = DiscussChannelMember
            .fields()
            .into_iter()
            .find(|f| f.name == "last_interest_dt")
            .unwrap();
        let default = field.default.expect("last_interest_dt has a default");
        let MethodSpec::Default(closure) = default else {
            panic!("the default is a closure");
        };
        let recs = test_member_recs();
        let value = closure(&recs).await.unwrap();
        let dt = value.as_datetime().expect("a datetime");
        let now = odoo_orm::fields_temporal::datetime_now();
        assert_eq!(now - dt, chrono::Duration::seconds(1));
    }

    #[tokio::test]
    async fn test_compute_is_unread_follows_the_counter() {
        let recs = test_member_recs();
        let compute = method_fn("_compute_is_unread");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        // on the empty recordset the loop does nothing (like Python)
        let ret = compute(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[tokio::test]
    async fn test_cleanup_expired_mutes_uses_the_domain() {
        // the search on the null cursor returns no rows, the write is a no-op
        let recs = test_member_recs();
        let cleanup = method_fn("_cleanup_expired_mutes");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let ret = cleanup(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[test]
    fn test_sfumode_threshold_matches_python() {
        assert_eq!(SFU_MODE_THRESHOLD, 3);
        assert_eq!(default_flags().depends, Vec::<String>::new());
    }
}
