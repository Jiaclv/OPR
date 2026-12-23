//! Port of `odoo/addons/mail/models/discuss/discuss_channel.py` lines
//! 1586-2181, methods part (unit mail-mdl-discuss_discuss_channel_3): the 30
//! methods of `discuss.channel` whose `def` lies between line 1586
//! (`_broadcast`) and the end of the file (`web_read_group`). The class head
//! (meta, class attributes and fields) and the methods of lines 85-1579 are
//! the `discuss_discuss_channel.rs` / `discuss_discuss_channel_2.rs` units.
//!
//! The extension is the pure-`_inherit` part of the class (contract §13): the
//! `ModelDef` declares no field, it only registers the methods. The bodies
//! live in the submodules next to this file: `shared` (the `Value`-boundary
//! plumbing and the small `Markup`/`format_list`/`striptags` helpers),
//! `members` (the broadcast / member management and the chat creation,
//! discuss_channel.py:1586-1672, 1805-1870, 1907-2008), `channels` (the
//! pinning, the action and the channel creation/queries, :1605-1613,
//! 1787-1802, 1872-1936, 2010-2072), `store` (the Store-driven methods,
//! :1674-1783, 1913-1915, 2074-2079 — their bodies are `todo!()` while
//! `mail.tools.discuss::Store` is not ported) and `commands` (the slash
//! commands and the `web_read_group` override, :2085-2181).

#[path = "discuss_discuss_channel_3/shared.rs"]
pub mod shared;
#[path = "discuss_discuss_channel_3/store.rs"]
pub mod store;
#[path = "discuss_discuss_channel_3/channels.rs"]
pub mod channels;
#[path = "discuss_discuss_channel_3/members.rs"]
pub mod members;
#[path = "discuss_discuss_channel_3/commands.rs"]
pub mod commands;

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
/// discuss_channel.py:1586-2181 (the defining class of `discuss.channel` is
/// the `discuss_discuss_channel.rs` unit).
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
        // (`discuss_discuss_channel.rs`)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === BROADCAST / PERSONAS / MEMBERS (discuss_channel.py:
            //     1586-1672, members.rs) ===
            Method::new("_broadcast", members::_broadcast),
            Method::new("set_message_pin", channels::set_message_pin),
            Method::new(
                "_find_or_create_member_for_self",
                members::_find_or_create_member_for_self,
            ),
            Method::new(
                "_find_or_create_persona_for_channel",
                members::_find_or_create_persona_for_channel,
            ),
            // === STORE (discuss_channel.py:1674-1783, store.rs) ===
            Method::new("_store_target", store::_store_target),
            Method::new("_store_rtc_update_fields", store::_store_rtc_update_fields),
            Method::new("_store_channel_fields", store::_store_channel_fields),
            // === INSTANT MESSAGING API (discuss_channel.py:1787-1968) ===
            Method::new("action_view_recordings", channels::action_view_recordings),
            // @api.model
            Method::new("_get_or_create_chat", members::_get_or_create_chat).model(),
            Method::new("_allow_invite_by_email", channels::_allow_invite_by_email),
            Method::new(
                "_types_allowing_seen_infos",
                channels::_types_allowing_seen_infos,
            ),
            Method::new("_types_allowing_unfollow", channels::_types_allowing_unfollow),
            Method::new(
                "_member_based_naming_channel_types",
                channels::_member_based_naming_channel_types,
            ),
            Method::new(
                "_lazy_load_members_channel_types",
                channels::_lazy_load_members_channel_types,
            ),
            Method::new("channel_rename", channels::channel_rename),
            Method::new(
                "channel_change_description",
                channels::channel_change_description,
            ),
            Method::new("channel_join", members::channel_join),
            Method::new("open_chat_window_action", store::open_chat_window_action),
            // @api.model
            Method::new("_create_channel", channels::_create_channel).model(),
            // @api.model
            Method::new("_create_group", members::_create_group).model(),
            Method::new("_create_sub_channel", members::_create_sub_channel),
            // === LAST MESSAGE QUERIES (discuss_channel.py:2010-2072,
            //     channels.rs) ===
            Method::new("_get_last_messages", channels::_get_last_messages),
            Method::new(
                "_get_last_needaction_messages",
                channels::_get_last_needaction_messages,
            ),
            Method::new("_clean_empty_message", channels::_clean_empty_message),
            Method::new(
                "_store_message_update_extra_fields",
                store::_store_message_update_extra_fields,
            ),
            Method::new(
                "_store_open_chat_window_fields",
                store::_store_open_chat_window_fields,
            ),
            // === COMMANDS (discuss_channel.py:2085-2181, commands.rs) ===
            Method::new("execute_command_help", commands::execute_command_help),
            Method::new(
                "_execute_command_help_message_extra",
                commands::_execute_command_help_message_extra,
            ),
            Method::new("execute_command_who", commands::execute_command_who),
            // @api.model
            Method::new("web_read_group", commands::web_read_group).model(),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(DiscussChannelMethods)]
}

#[cfg(test)]
#[path = "discuss_discuss_channel_3/tests.rs"]
mod tests;
