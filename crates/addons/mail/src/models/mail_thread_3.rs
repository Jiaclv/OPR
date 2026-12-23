//! Port of `odoo/addons/mail/models/mail_thread.py` lines 1578-3041, methods
//! part (unit mail-mdl-mail_thread_3): the 28 methods of `mail.thread` whose
//! `def` lies between line 1578 (`message_new`) and line 3041 (the end of
//! `_message_log`). The class head (meta, class attributes and fields) is the
//! `mail_thread.rs` unit; the methods of `mail_thread.py:76-1576` are the
//! `mail_thread_2.rs` unit and the rest of the file is ported by
//! `mail_thread_4.rs` / `mail_thread_5.rs`.
//!
//! The extension is the pure-`_inherit` part of the class (contract §13): the
//! `ModelDef` declares no field, it only registers the methods. The bodies
//! live in the submodules next to this file: `shared` (the `Value`-boundary
//! plumbing and the raw-email helpers), `parse` (the incoming-email parsing,
//! mail_thread.py:1578-2079), `partners` (the recipients management tools,
//! :2081-2278), `post` (the message_post main flow, :2280-2655) and `wrappers`
//! (the posting wrappers and message_notify, :2657-3041).
//!
//! The email messages cross the `Value` boundary as raw RFC 2822 bytes (the
//! convention of the ported `ir.mail_server` and of mail_thread_2), and the
//! recordsets Python keeps inside `message_dict` / the gateway routes travel
//! as ids.

#[path = "mail_thread_3/shared.rs"]
pub mod shared;
#[path = "mail_thread_3/parse.rs"]
pub mod parse;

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
/// mail_thread.py:1578-3041 (the defining class of `mail.thread` is the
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
            // === THE MAIL GATEWAY: THREAD HOOKS (mail_thread.py:1578-1651,
            //     parse.rs) ===
            // @api.model
            Method::new("message_new", parse::message_new).model(),
            Method::new("message_update", parse::message_update),
            Method::new("_message_receive_bounce", parse::_message_receive_bounce),
            Method::new("_message_reset_bounce", parse::_message_reset_bounce),
            // === MESSAGE PARSING (mail_thread.py:1653-2079, parse.rs) ===
            Method::new(
                "_message_parse_extract_payload_postprocess",
                parse::_message_parse_extract_payload_postprocess,
            ),
            Method::new("_message_parse_extract_payload", parse::_message_parse_extract_payload),
            Method::new("_message_parse_extract_bounce", parse::_message_parse_extract_bounce),
            // @api.model
            Method::new("message_parse", parse::message_parse).model(),
            Method::new("_message_parse_extract_from_parent", parse::_message_parse_extract_from_parent),
            Method::new("_message_parse_post_process", parse::_message_parse_post_process),
            Method::new("_get_bounced_message_data", parse::_get_bounced_message_data),
            Method::new("_get_parent_message", parse::_get_parent_message),
            // === RECIPIENTS MANAGEMENT TOOLS (mail_thread.py:2081-2278,
            //     partners.rs) ===
            Method::new(
                "_partner_find_from_emails_single",
                partners::_partner_find_from_emails_single,
            ),
            Method::new("_partner_find_from_emails", partners::_partner_find_from_emails),
            Method::new("_mail_find_user_for_gateway", partners::_mail_find_user_for_gateway),
            // @api.model
            Method::new("_mail_find_partner_from_emails", partners::_mail_find_partner_from_emails).model(),
            Method::new("_get_customer_information", partners::_get_customer_information),
            // === MESSAGE POST MAIN (mail_thread.py:2280-2655, post.rs) ===
            Method::new("message_post", post::message_post),
            Method::new("_message_post_after_hook", post::_message_post_after_hook),
            Method::new("_message_mail_after_hook", post::_message_mail_after_hook),
            Method::new("_process_attachments_for_post", post::_process_attachments_for_post),
            Method::new("_create_attachments_for_post", post::_create_attachments_for_post),
            Method::new(
                "_process_attachments_for_template_post",
                post::_process_attachments_for_template_post,
            ),
            // === MESSAGE POST API / WRAPPERS (mail_thread.py:2657-3041,
            //     wrappers.rs) ===
            Method::new("message_mail_with_source", wrappers::message_mail_with_source),
            Method::new("message_post_with_source", wrappers::message_post_with_source),
            Method::new("message_notify", wrappers::message_notify),
            Method::new("_message_log_with_view", wrappers::_message_log_with_view),
            Method::new("_message_log", wrappers::_message_log),
        ]
    }
}

#[path = "mail_thread_3/partners.rs"]
pub mod partners;
#[path = "mail_thread_3/post.rs"]
pub mod post;
#[path = "mail_thread_3/wrappers.rs"]
pub mod wrappers;

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailThreadMethods)]
}

#[cfg(test)]
#[path = "mail_thread_3/tests.rs"]
mod tests;
