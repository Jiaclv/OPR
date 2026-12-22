//! Port of `odoo/addons/mail/models/mail_thread.py` lines 76-1576, methods part
//! (unit mail-mdl-mail_thread_2): the 49 methods of `mail.thread` whose `def`
//! lies between line 186 (`_compute_message_partner_ids`) and line 1576 (the
//! end of `message_process`). The class head (meta, class attributes and
//! fields) is the `mail_thread.rs` unit; the rest of the file is ported by
//! `mail_thread_3.rs` … `mail_thread_5.rs`.
//!
//! The extension is the pure-`_inherit` part of the class (contract §13): the
//! `ModelDef` declares no field, it only registers the methods. The bodies
//! live in the submodules next to this file: `computes` (the message counters
//! and their search methods, mail_thread.py:186-340), `crud` (create/write/
//! unlink and the model helpers, :346-536), `track` (the tracking message
//! generation, :546-791), `routing` (bounce handling and loop detection,
//! :797-1170), `gateway` (the mail gateway, :1172-1576) and `shared` (the
//! `Value`-boundary plumbing and the `Route` type).
//!
//! The email messages of the gateway cross the `Value` boundary as raw RFC 2822
//! bytes (the convention of the ported `ir.mail_server`), and the recordsets
//! Python keeps inside `message_dict` (`bounced_message`, `bounced_partner`)
//! travel as ids.

#[path = "mail_thread_2/shared.rs"]
pub mod shared;
#[path = "mail_thread_2/computes.rs"]
pub mod computes;
#[path = "mail_thread_2/crud.rs"]
pub mod crud;
#[path = "mail_thread_2/track.rs"]
pub mod track;
#[path = "mail_thread_2/routing.rs"]
pub mod routing;
#[path = "mail_thread_2/gateway.rs"]
pub mod gateway;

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
/// mail_thread.py:186-1576 (the defining class of `mail.thread` is the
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
            // === MESSAGE COUNTERS (mail_thread.py:186-340, computes.rs) ===
            // @api.depends('message_follower_ids')
            Method::new("_compute_message_partner_ids", computes::_compute_message_partner_ids)
                .depends(&["message_follower_ids"]),
            Method::new("_inverse_message_partner_ids", computes::_inverse_message_partner_ids),
            // @api.model
            Method::new("_search_message_partner_ids", computes::_search_message_partner_ids).model(),
            // @api.depends('message_follower_ids')
            Method::new("_compute_message_is_follower", computes::_compute_message_is_follower)
                .depends(&["message_follower_ids"]),
            // @api.model
            Method::new("_search_message_is_follower", computes::_search_message_is_follower).model(),
            Method::new("_compute_has_message", computes::_compute_has_message),
            Method::new("_search_has_message", computes::_search_has_message),
            Method::new("_compute_message_needaction", computes::_compute_message_needaction),
            // @api.model
            Method::new("_search_message_needaction", computes::_search_message_needaction).model(),
            Method::new("_compute_message_has_error", computes::_compute_message_has_error),
            // @api.model
            Method::new("_search_message_has_error", computes::_search_message_has_error).model(),
            Method::new(
                "_compute_message_attachment_count",
                computes::_compute_message_attachment_count,
            ),
            // === CRUD (mail_thread.py:346-536, crud.rs) ===
            // @api.model_create_multi
            Method::new("create", crud::create).create_multi(),
            Method::new("write", crud::write),
            Method::new("unlink", crud::unlink),
            // @api.model
            Method::new("get_empty_list_help", crud::get_empty_list_help).model(),
            // @api.model
            Method::new("get_views", crud::get_views).model(),
            // the BaseModel method is @api.private; the override keeps it
            Method::new("_compute_field_value", crud::_compute_field_value).private(),
            Method::new("_creation_subtype", crud::_creation_subtype),
            Method::new("_creation_message", crud::_creation_message),
            Method::new("_check_can_update_message_content", crud::_check_can_update_message_content),
            // === TRACKING / LOG (mail_thread.py:546-791, track.rs) ===
            Method::new("_track_clear", track::_track_clear),
            Method::new("_track_execute", track::_track_execute),
            Method::new("_track_set_log_author", track::_track_set_log_author),
            Method::new("_track_set_log_message", track::_track_set_log_message),
            Method::new("_track_set_log_message_for_target", track::_track_set_log_message_for_target),
            Method::new("_track_add", track::_track_add),
            Method::new("_track_record", track::_track_record),
            Method::new("_track_log", track::_track_log),
            Method::new("_track_log_get_default_body", track::_track_log_get_default_body),
            Method::new("_track_log_get_default_subtype", track::_track_log_get_default_subtype),
            Method::new("_track_clear_for_template", track::_track_clear_for_template),
            Method::new("_track_prepare_for_template", track::_track_prepare_for_template),
            Method::new("_track_finalize_for_template", track::_track_finalize_for_template),
            Method::new("_track_post_template", track::_track_post_template),
            Method::new("_track_template_parameters", track::_track_template_parameters),
            // === MAIL GATEWAY (mail_thread.py:797-1170, routing.rs) ===
            Method::new("_routing_warn", routing::_routing_warn),
            Method::new("_routing_create_bounce_email", routing::_routing_create_bounce_email),
            // @api.model
            Method::new("_routing_handle_bounce", routing::_routing_handle_bounce).model(),
            // @api.model
            Method::new("_routing_check_route", routing::_routing_check_route).model(),
            // @api.model
            Method::new("_routing_reset_bounce", routing::_routing_reset_bounce).model(),
            // @api.model
            Method::new("_detect_is_bounce", routing::_detect_is_bounce).model(),
            // @api.model
            Method::new("_detect_loop_sender_domain", routing::_detect_loop_sender_domain).model(),
            // @api.model
            Method::new("_detect_loop_sender", routing::_detect_loop_sender).model(),
            // @api.model
            Method::new("_detect_loop_headers", routing::_detect_loop_headers).model(),
            // @api.model
            Method::new("_detect_write_to_catchall", routing::_detect_write_to_catchall).model(),
            // === THE MAIL GATEWAY ENTRY POINTS (mail_thread.py:1172-1576,
            //     gateway.rs) ===
            // @api.model
            Method::new("message_route", gateway::message_route).model(),
            // @api.model
            Method::new("_message_route_process", gateway::_message_route_process).model(),
            // @api.model
            Method::new("message_process", gateway::message_process).model(),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailThreadMethods)]
}

#[cfg(test)]
#[path = "mail_thread_2/tests.rs"]
mod tests;
