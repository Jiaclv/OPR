//! Port of `odoo/addons/mail/models/discuss/discuss_channel.py` lines 85-1579,
//! methods part (unit mail-mdl-discuss_discuss_channel_2): the 72 methods of
//! `discuss.channel` whose `def` lies between line 96
//! (`_generate_random_token`) and line 1579 (the end of `_get_access_action`).
//! The class head (meta, class attributes, fields and SQL constraints) is the
//! `discuss_channel.rs` unit; the rest of the file is ported by
//! `discuss_channel_3.rs` (discuss_channel.py:1586-2181).
//!
//! The extension is the pure-`_inherit` part of the class (contract §13): the
//! `ModelDef` declares no field, it only registers the methods. The bodies live
//! in the submodules next to this file: `computes` (the constraints and the
//! computes of the head, discuss_channel.py:96-512), `crud` (the channel
//! creation, `write` and the deferred `last_interest_dt`, :518-845), `members`
//! (the members management and the invitations, :851-1139), `rtc` (the RTC
//! helpers, :1145-1239), `notify` (the notification recipients, :1245-1440) and
//! `post` (the message-posting side, :1442-1579).
//!
//! The methods whose bodies need `mail.tools.discuss.Store` (`_sync_field_names`,
//! the Store parts of `create`, `_subscribe_users_automatically`,
//! `action_unfollow`, `_add_members`, `_rtc_cancel_invitations`, `_notify_thread`
//! and `_bus_send_attachment_ownership`) keep a `todo!()` at the Store call —
//! see the status file.

#[path = "discuss_discuss_channel_2/shared.rs"]
pub mod shared;
#[path = "discuss_discuss_channel_2/computes.rs"]
pub mod computes;
#[path = "discuss_discuss_channel_2/crud.rs"]
pub mod crud;
#[path = "discuss_discuss_channel_2/members.rs"]
pub mod members;
#[path = "discuss_discuss_channel_2/rtc.rs"]
pub mod rtc;
#[path = "discuss_discuss_channel_2/notify.rs"]
pub mod notify;
#[path = "discuss_discuss_channel_2/post.rs"]
pub mod post;

use std::sync::Arc;

// The unit convention: every file starts with the prelude import. This file
// only describes metadata, so nothing of the prelude is used yet (the
// submodules carry the bodies).
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

/// The `_inherit = 'discuss.channel'` extension holding the methods of
/// discuss_channel.py:96-1579 (the defining class of `discuss.channel` is the
/// `discuss_channel.rs` unit).
pub struct DiscussChannelMethods;

impl ModelDef for DiscussChannelMethods {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'discuss.channel'`, no `_name`: a pure extension.
        ModelMeta::extending(&["discuss.channel"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the fields of the class belong to the defining unit
        // (`discuss_channel.rs`)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === CLASS HEAD (discuss_channel.py:96-512, computes.rs) ===
            // @api.model
            Method::new("_generate_random_token", computes::_generate_random_token).model(),
            // @api.constrains("from_message_id")
            Method::new("_constraint_from_message_id", computes::_constraint_from_message_id)
                .constrains(&["from_message_id"]),
            // @api.constrains("parent_channel_id")
            Method::new("_constraint_parent_channel_id", computes::_constraint_parent_channel_id)
                .constrains(&["parent_channel_id"]),
            // @api.constrains('channel_member_ids')
            Method::new("_constraint_partners_chat", computes::_constraint_partners_chat)
                .constrains(&["channel_member_ids"]),
            // @api.constrains('group_public_id', 'group_ids')
            Method::new("_constraint_group_id_channel", computes::_constraint_group_id_channel)
                .constrains(&["group_public_id", "group_ids"]),
            // @api.depends("channel_name_member_ids", "name")
            Method::new("_compute_display_name", computes::_compute_display_name)
                .depends(&["channel_name_member_ids", "name"]),
            // @api.depends("channel_member_ids")
            Method::new("_compute_channel_name_member_ids", computes::_compute_channel_name_member_ids)
                .depends(&["channel_member_ids"]),
            // @api.depends("channel_type", "is_member") @api.depends_context("uid", "guest")
            Method::new("_compute_can_join", computes::_compute_can_join)
                .depends(&["channel_type", "is_member"])
                .depends_context(&["uid", "guest"]),
            // @api.depends("channel_type", "is_member") @api.depends_context("uid", "guest")
            Method::new("_compute_can_leave", computes::_compute_can_leave)
                .depends(&["channel_type", "is_member"])
                .depends_context(&["uid", "guest"]),
            // @api.depends("channel_type", "is_member", "group_public_id")
            // @api.depends_context("uid", "guest")
            Method::new("_compute_is_editable", computes::_compute_is_editable)
                .depends(&["channel_type", "is_member", "group_public_id"])
                .depends_context(&["uid", "guest"]),
            // @api.depends('channel_type', 'default_display_mode', 'display_name',
            //              'image_128', 'uuid', 'channel_member_ids.partner_id.image_128',
            //              'channel_member_ids.partner_id.name')
            // @api.depends_context('uid', 'guest')
            Method::new("_compute_avatar_128", computes::_compute_avatar_128)
                .depends(&[
                    "channel_type",
                    "default_display_mode",
                    "display_name",
                    "image_128",
                    "uuid",
                    "channel_member_ids.partner_id.image_128",
                    "channel_member_ids.partner_id.name",
                ])
                .depends_context(&["uid", "guest"]),
            // @api.depends('avatar_128') @api.depends_context('uid', 'guest')
            Method::new("_compute_avatar_cache_key", computes::_compute_avatar_cache_key)
                .depends(&["avatar_128"])
                .depends_context(&["uid", "guest"]),
            Method::new("_get_avatar_128_access_token", computes::_get_avatar_128_access_token),
            Method::new("_generate_avatar", computes::_generate_avatar),
            // @api.depends('channel_member_ids.partner_id')
            Method::new("_compute_channel_partner_ids", computes::_compute_channel_partner_ids)
                .depends(&["channel_member_ids.partner_id"]),
            Method::new("_inverse_channel_partner_ids", computes::_inverse_channel_partner_ids),
            Method::new("_search_channel_partner_ids", computes::_search_channel_partner_ids),
            Method::new("_member_indices", computes::_member_indices),
            // no depends: the combination is frozen at creation, a member deleted
            // for history keeps it (discuss_channel.py:390)
            Method::new("_compute_member_indices", computes::_compute_member_indices),
            // @api.depends_context('uid', 'guest') @api.depends('channel_member_ids')
            Method::new("_compute_is_member", computes::_compute_is_member)
                .depends_context(&["uid", "guest"])
                .depends(&["channel_member_ids"]),
            Method::new("_search_is_member", computes::_search_is_member),
            // @api.depends_context("uid", "guest") @api.depends("channel_member_ids")
            Method::new("_compute_self_member_id", computes::_compute_self_member_id)
                .depends_context(&["uid", "guest"])
                .depends(&["channel_member_ids"]),
            Method::new("_search_self_member_id", computes::_search_self_member_id),
            // @api.depends_context("uid", "guest")
            // @api.depends("is_readonly", "self_member_id.channel_role")
            Method::new(
                "_compute_can_self_edit_readonly_channel",
                computes::_compute_can_self_edit_readonly_channel,
            )
            .depends_context(&["uid", "guest"])
            .depends(&["is_readonly", "self_member_id.channel_role"]),
            // @api.depends("channel_member_ids.rtc_inviting_session_id")
            Method::new("_compute_invited_member_ids", computes::_compute_invited_member_ids)
                .depends(&["channel_member_ids.rtc_inviting_session_id"]),
            // @api.depends("call_history_ids.end_dt", "create_date",
            //              "default_display_mode", "parent_channel_id")
            Method::new("_compute_meeting_dt", computes::_compute_meeting_dt)
                .depends(&["call_history_ids.end_dt", "create_date", "default_display_mode", "parent_channel_id"]),
            // @api.depends('channel_member_ids')
            Method::new("_compute_member_count", computes::_compute_member_count).depends(&["channel_member_ids"]),
            // @api.depends("message_ids")
            Method::new("_compute_message_count", computes::_compute_message_count).depends(&["message_ids"]),
            // @api.depends("channel_type", "parent_channel_id.group_public_id")
            Method::new("_compute_group_public_id", computes::_compute_group_public_id)
                .depends(&["channel_type", "parent_channel_id.group_public_id"]),
            // @api.depends('uuid')
            Method::new("_compute_invitation_url", computes::_compute_invitation_url).depends(&["uuid"]),
            // === CRUD (discuss_channel.py:518-845, crud.rs) ===
            // @api.model
            Method::new(
                "_get_allowed_channel_member_create_params",
                crud::_get_allowed_channel_member_create_params,
            )
            .model(),
            // @api.model_create_multi
            Method::new("create", crud::create).create_multi(),
            Method::new("action_reset_invitation_uuid", crud::action_reset_invitation_uuid),
            // @api.model
            Method::new("_setup_builtin_channels", crud::_setup_builtin_channels).model(),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_channel", crud::_unlink_channel).ondelete(false),
            Method::new("write", crud::write),
            Method::new("_sync_field_names", crud::_sync_field_names),
            Method::new("_update_last_interest_dt", crud::_update_last_interest_dt),
            Method::new("_sync_last_interest_dt", crud::_sync_last_interest_dt),
            Method::new("_cron_sync_last_interest_dt", crud::_cron_sync_last_interest_dt),
            // === MEMBERS MANAGEMENT (discuss_channel.py:851-1139, members.rs) ===
            Method::new("_subscribe_users_automatically", members::_subscribe_users_automatically),
            Method::new(
                "_subscribe_users_automatically_get_members",
                members::_subscribe_users_automatically_get_members,
            ),
            Method::new("action_unfollow", members::action_unfollow),
            Method::new("_add_members", members::_add_members),
            Method::new("_get_member_join_notification", members::_get_member_join_notification),
            Method::new("_get_invite_urls_by_emails", members::_get_invite_urls_by_emails),
            // @api.readonly
            Method::new("get_invite_partner_domain", members::get_invite_partner_domain).readonly(),
            Method::new("invite_by_email", members::invite_by_email),
            // === RTC (discuss_channel.py:1145-1239, rtc.rs) ===
            Method::new("_get_today_bounds", rtc::_get_today_bounds),
            Method::new("_get_meeting_today_domain", rtc::_get_meeting_today_domain),
            Method::new("_get_meeting_ongoing_domain", rtc::_get_meeting_ongoing_domain),
            Method::new("_get_call_notification_tag", rtc::_get_call_notification_tag),
            Method::new("_has_recording_feature", rtc::_has_recording_feature),
            Method::new("_has_transcription_feature", rtc::_has_transcription_feature),
            Method::new("_get_recording_address", rtc::_get_recording_address),
            Method::new("_rtc_cancel_invitations", rtc::_rtc_cancel_invitations),
            // === NOTIFICATION (discuss_channel.py:1245-1440, notify.rs) ===
            Method::new("_notify_get_recipients", notify::_notify_get_recipients),
            Method::new("_notify_get_recipients_groups", notify::_notify_get_recipients_groups),
            Method::new("_get_notify_valid_parameters", notify::_get_notify_valid_parameters),
            Method::new("_notify_thread", notify::_notify_thread),
            Method::new("_bus_send_attachment_ownership", notify::_bus_send_attachment_ownership),
            Method::new(
                "_notify_by_web_push_prepare_payload",
                notify::_notify_by_web_push_prepare_payload,
            ),
            Method::new("_notify_thread_by_web_push", notify::_notify_thread_by_web_push),
            Method::new("_message_receive_bounce", notify::_message_receive_bounce),
            // === MESSAGE POSTING (discuss_channel.py:1442-1579, post.rs) ===
            Method::new("_get_allowed_message_params", post::_get_allowed_message_params),
            Method::new("_get_allowed_message_partner_ids", post::_get_allowed_message_partner_ids),
            Method::new("message_post", post::message_post),
            Method::new("_message_post_after_hook", post::_message_post_after_hook),
            Method::new("_message_update_content", post::_message_update_content),
            Method::new("_check_can_update_message_content", post::_check_can_update_message_content),
            Method::new(
                "_mail_get_operation_for_mail_message_operation",
                post::_mail_get_operation_for_mail_message_operation,
            ),
            Method::new("_create_attachments_for_post", post::_create_attachments_for_post),
            Method::new("_message_subscribe", post::_message_subscribe),
            Method::new("_should_invite_members_to_join_call", post::_should_invite_members_to_join_call),
            Method::new("_get_access_action", post::_get_access_action),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(DiscussChannelMethods)]
}

#[cfg(test)]
#[path = "discuss_discuss_channel_2/tests.rs"]
mod tests;
