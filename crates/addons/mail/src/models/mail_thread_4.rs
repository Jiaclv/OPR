//! Port of `odoo/addons/mail/models/mail_thread.py` lines 3043-4519 (unit
//! mail-mdl-mail_thread_4): the message-log helpers of `mail.thread`
//! (`_message_log_batch`, `set_message_pin`, the author / parent / subject /
//! `_message_create` computations), the parameter / source validation of the
//! posting APIs, and the whole notification API (`_notify_thread` and the
//! inbox / email / web-push dispatches, the classified-recipients iterator,
//! the recipients computation and the default groups).
//!
//! The extension is the pure-`_inherit` part of the class (contract §13): the
//! `ModelDef` declares no field, it only registers the methods. The bodies
//! live in the submodules next to this file: `shared` (the `Value`-boundary
//! plumbing), `textwrap` (the `textwrap.shorten` port), `messages` (:3043-
//! 3273), `parameters` (:3275-3450), `notify` (:3452-3890), `notify_email`
//! (:3892-4151), `web_push` (:4153-4308) and `recipients` (:4310-4519).
//!
//! The conventions of the mail-mdl-mail_thread_2 unit apply: the `message`
//! recordsets of the notify chain travel as their ids, the recordsets inside
//! `render_values` / `_get_source_from_ref` as `(model_name, [ids])` tuples,
//! and the dict reads keyed by record id use the decimal id strings.

#[path = "mail_thread_4/shared.rs"]
pub mod shared;
#[path = "mail_thread_4/textwrap.rs"]
pub mod textwrap;
#[path = "mail_thread_4/messages.rs"]
pub mod messages;
#[path = "mail_thread_4/parameters.rs"]
pub mod parameters;
#[path = "mail_thread_4/notify.rs"]
pub mod notify;
#[path = "mail_thread_4/notify_email.rs"]
pub mod notify_email;
#[path = "mail_thread_4/web_push.rs"]
pub mod web_push;
#[path = "mail_thread_4/recipients.rs"]
pub mod recipients;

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
/// mail_thread.py:3043-4519 (the defining class of `mail.thread` is the
/// `mail_thread.rs` unit).
pub struct MailThreadNotifyMethods;

impl ModelDef for MailThreadNotifyMethods {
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
            // === MESSAGE HELPERS (mail_thread.py:3043-3273, messages.rs) ===
            Method::new("_message_log_batch", messages::_message_log_batch),
            Method::new("set_message_pin", messages::set_message_pin),
            Method::new("_message_compute_author", messages::_message_compute_author),
            Method::new(
                "_message_compute_body_with_trackings",
                messages::_message_compute_body_with_trackings,
            ),
            Method::new("_message_compute_real_author", messages::_message_compute_real_author),
            Method::new("_message_compute_parent_id", messages::_message_compute_parent_id),
            Method::new("_message_compute_subject", messages::_message_compute_subject),
            Method::new("_message_create", messages::_message_create),
            // === PARAMETER / SOURCE VALIDATION (mail_thread.py:3275-3450,
            //     parameters.rs) ===
            Method::new(
                "_get_message_create_valid_field_names",
                parameters::_get_message_create_valid_field_names,
            ),
            Method::new(
                "_get_message_create_ignore_field_names",
                parameters::_get_message_create_ignore_field_names,
            ),
            Method::new(
                "_get_message_parameters_updated_for_rendering",
                parameters::_get_message_parameters_updated_for_rendering,
            ),
            Method::new("_get_source_from_ref", parameters::_get_source_from_ref),
            Method::new("_get_log_valid_parameters", parameters::_get_log_valid_parameters),
            Method::new("_get_notify_valid_parameters", parameters::_get_notify_valid_parameters),
            // @api.model
            Method::new("_is_notification_scheduled", parameters::_is_notification_scheduled).model(),
            Method::new("_raise_for_invalid_parameters", parameters::_raise_for_invalid_parameters),
            // === NOTIFICATION API (mail_thread.py:3452-3890, notify.rs) ===
            Method::new("_notify_cancel_by_type_generic", notify::_notify_cancel_by_type_generic),
            // @api.model
            Method::new("notify_cancel_by_type", notify::notify_cancel_by_type).model(),
            Method::new("_notify_thread", notify::_notify_thread),
            Method::new("_notify_thread_by_inbox", notify::_notify_thread_by_inbox),
            Method::new("_notify_thread_by_email", notify::_notify_thread_by_email),
            Method::new(
                "_notify_get_classified_recipients_iterator",
                notify::_notify_get_classified_recipients_iterator,
            ),
            // === EMAIL RENDERING VALUES (mail_thread.py:3892-4151,
            //     notify_email.rs) ===
            Method::new(
                "_notify_by_email_prepare_rendering_context",
                notify_email::_notify_by_email_prepare_rendering_context,
            ),
            Method::new("_notify_by_email_render_layout", notify_email::_notify_by_email_render_layout),
            Method::new(
                "_notify_by_email_get_base_mail_values",
                notify_email::_notify_by_email_get_base_mail_values,
            ),
            Method::new(
                "_notify_by_email_get_final_mail_values",
                notify_email::_notify_by_email_get_final_mail_values,
            ),
            Method::new(
                "_notify_by_email_get_base_notification_values",
                notify_email::_notify_by_email_get_base_notification_values,
            ),
            // === WEB PUSH (mail_thread.py:4153-4308, web_push.rs) ===
            Method::new("_notify_thread_by_web_push", web_push::_notify_thread_by_web_push),
            Method::new("_web_push_get_partners_parameters", web_push::_web_push_get_partners_parameters),
            Method::new("_web_push_send_notification", web_push::_web_push_send_notification),
            Method::new(
                "_notify_by_web_push_prepare_payload",
                web_push::_notify_by_web_push_prepare_payload,
            ),
            // === RECIPIENTS (mail_thread.py:4310-4519, recipients.rs) ===
            Method::new("_notify_get_recipients", recipients::_notify_get_recipients),
            Method::new("_notify_get_recipients_groups", recipients::_notify_get_recipients_groups),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailThreadNotifyMethods)]
}

#[cfg(test)]
#[path = "mail_thread_4/tests.rs"]
mod tests;
