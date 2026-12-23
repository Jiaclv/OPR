//! Port of `odoo/addons/mail/models/mail_thread.py` lines 4521-5487, the
//! tail of the file (unit mail-mdl-mail_thread_5): the 32 methods of
//! `mail.thread` whose `def` lies between line 4521
//! (`_notify_get_recipients_groups_fillup`) and line 5486
//! (`_get_share_message_domain`). The class head (meta, class attributes and
//! fields) is the `mail_thread.rs` unit; the earlier methods are ported by
//! `mail_thread_2.rs`, `mail_thread_3.rs` and `mail_thread_4.rs`.
//!
//! The extension is the pure-`_inherit` part of the class (contract §13): the
//! `ModelDef` declares no field, it only registers the methods. The bodies
//! live in the submodules next to this file: `notify` (the recipients groups,
//! the action links and the out-of-office answers, mail_thread.py:4521-4803),
//! `web_push` (the web-push payload truncation, :4805-4876), `subscribe` (the
//! followers API and the auto subscription, :4882-5106), `store` (the
//! Store-driven field extractors, :5108-5117 and :5324-5449), `thread_update`
//! (the message move/update, :5149-5318) and `security` (the data attachments
//! and the controllers security helpers, :5437-5487).
//!
//! Conventions shared with the other mail_thread units: email messages cross
//! the `Value` boundary as raw RFC 2822 bytes, recordsets travel through the
//! dynamic calls as ids (a recordset of an unknown model as
//! `[model_name, [ids]]`), and recordsets inside the dicts/tuples of the
//! notification machinery travel as ids too (contract §13/§14).

#[path = "mail_thread_5/shared.rs"]
pub mod shared;
#[path = "mail_thread_5/notify.rs"]
pub mod notify;
#[path = "mail_thread_5/web_push.rs"]
pub mod web_push;
#[path = "mail_thread_5/subscribe.rs"]
pub mod subscribe;
#[path = "mail_thread_5/store.rs"]
pub mod store;
#[path = "mail_thread_5/thread_update.rs"]
pub mod thread_update;
#[path = "mail_thread_5/security.rs"]
pub mod security;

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

/// The `_inherit = 'mail.thread'` extension holding the methods of
/// mail_thread.py:4521-5487 (the defining class of `mail.thread` is the
/// `mail_thread.rs` unit).
pub struct MailThreadMethods;

impl ModelDef for MailThreadMethods {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'mail.thread'`, no `_name`: a pure extension.
        ModelMeta::extending(&["mail.thread"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the fields of the class belong to the defining unit (`mail_thread.rs`)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === NOTIFICATION RECIPIENTS (mail_thread.py:4521-4803, notify.rs) ===
            Method::new("_notify_get_recipients_groups_fillup", notify::_notify_get_recipients_groups_fillup),
            Method::new("_notify_get_recipients_classify", notify::_notify_get_recipients_classify),
            Method::new(
                "_notify_get_recipients_for_extra_notifications",
                notify::_notify_get_recipients_for_extra_notifications,
            ),
            Method::new("_notify_get_action_link", notify::_notify_get_action_link),
            Method::new("_notify_thread_with_out_of_office", notify::_notify_thread_with_out_of_office),
            Method::new(
                "_notify_thread_with_out_of_office_get_additional_users",
                notify::_notify_thread_with_out_of_office_get_additional_users,
            ),
            // @api.model
            Method::new("_encode_link", notify::_encode_link).model(),
            Method::new("_get_action_link_params", notify::_get_action_link_params),
            // @api.model
            Method::new("_get_model_description", notify::_get_model_description).model(),
            // === WEB PUSH (mail_thread.py:4805-4876, web_push.rs) ===
            // @api.model
            Method::new("_web_push_truncate_payload", web_push::_web_push_truncate_payload).model(),
            Method::new(
                "_truncate_payload_get_max_payload_length",
                web_push::_truncate_payload_get_max_payload_length,
            ),
            // === FOLLOWERS API (mail_thread.py:4882-5106, subscribe.rs) ===
            Method::new(
                "message_update_siblings_subscription",
                subscribe::message_update_siblings_subscription,
            ),
            Method::new("message_subscribe", subscribe::message_subscribe),
            Method::new("_message_subscribe", subscribe::_message_subscribe),
            Method::new("message_unsubscribe", subscribe::message_unsubscribe),
            Method::new("_message_auto_subscribe_followers", subscribe::_message_auto_subscribe_followers),
            Method::new("_message_auto_subscribe_notify", subscribe::_message_auto_subscribe_notify),
            Method::new("_message_auto_subscribe", subscribe::_message_auto_subscribe),
            // === STORE (mail_thread.py:5108-5117 and :5324-5449, store.rs) ===
            // @api.readonly
            Method::new("message_get_followers", store::message_get_followers).readonly(),
            Method::new("_store_message_followers_fields", store::_store_message_followers_fields),
            // === THREAD MESSAGE UPDATE (mail_thread.py:5149-5318, thread_update.rs) ===
            Method::new("message_change_thread", thread_update::message_change_thread),
            Method::new("_message_update_content", thread_update::_message_update_content),
            Method::new("_clean_empty_message", thread_update::_clean_empty_message),
            Method::new("_store_message_update_extra_fields", thread_update::_store_message_update_extra_fields),
            // === STORE (continued, mail_thread.py:5324-5449) ===
            Method::new("_store_thread_fields", store::_store_thread_fields),
            // === CONTROLLERS SECURITY HELPERS
            //     (mail_thread.py:5437-5487, security.rs) ===
            Method::new("_get_mail_thread_data_attachments", security::_get_mail_thread_data_attachments),
            Method::new("_store_target", store::_store_target),
            Method::new("_get_allowed_message_params", security::_get_allowed_message_params),
            // @api.model
            Method::new("_get_allowed_access_params", security::_get_allowed_access_params).model(),
            Method::new("_get_thread_with_access", security::_get_thread_with_access),
            Method::new("_get_customer_portal_message_types", security::_get_customer_portal_message_types),
            Method::new("_get_share_message_domain", security::_get_share_message_domain),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailThreadMethods)]
}

#[cfg(test)]
#[path = "mail_thread_5/tests.rs"]
mod tests;
