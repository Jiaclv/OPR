//! Port of `odoo/addons/mail/wizard/mail_compose_message.py` lines 1479-1756
//! (unit mail-wiz-mail_compose_message_2): the methods of
//! `MailComposeMessage` (`mail.compose.message`) whose `def` lies between
//! line 1479 (`_process_mail_values_state`) and line 1756 (the end of
//! `_set_value_from_template`). The class head (meta, fields and the methods
//! of lines 1-1477) is the `mail_compose_message.rs` unit.
//!
//! The extension is the pure-`_inherit` part of the class (contract §13): the
//! `ModelDef` declares no field, it only registers the methods. The bodies
//! live in the submodules next to this file: `shared` (the `Value`-boundary
//! plumbing and the local port of `mail.tools.parser.parse_res_ids`),
//! `values` (the state processing of the mass-mail values and the
//! template-based generation, mail_compose_message.py:1479-1594), `emails`
//! (the email management helpers, :1600-1668) and `utils` (the composer
//! parsers and the template value setter, :1674-1756).

#[path = "mail_compose_message_2/shared.rs"]
pub mod shared;
#[path = "mail_compose_message_2/values.rs"]
pub mod values;
#[path = "mail_compose_message_2/emails.rs"]
pub mod emails;
#[path = "mail_compose_message_2/utils.rs"]
pub mod utils;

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

/// The extension of `mail.compose.message` holding the methods of
/// mail_compose_message.py:1479-1756 (the defining class is the
/// `mail_compose_message.rs` unit).
pub struct MailComposeMessageMethods;

impl ModelDef for MailComposeMessageMethods {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'mail.compose.message'` (through the `_name` of the
        // defining unit), no `_name` here: a pure extension.
        ModelMeta::extending(&["mail.compose.message"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the fields of the class belong to the defining unit
        // (`mail_compose_message.rs`)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === VALUES STATE PROCESSING (mail_compose_message.py:1479-1594,
            //     values.rs) ===
            Method::new("_process_mail_values_state", values::_process_mail_values_state),
            Method::new("_generate_template_for_composer", values::_generate_template_for_composer),
            // === EMAIL MANAGEMENT (mail_compose_message.py:1600-1668, emails.rs) ===
            Method::new("_get_blacklist_record_ids", emails::_get_blacklist_record_ids),
            Method::new("_get_done_emails", emails::_get_done_emails),
            Method::new("_get_optout_emails", emails::_get_optout_emails),
            Method::new("_get_recipients_data", emails::_get_recipients_data),
            // === MISC UTILS (mail_compose_message.py:1674-1756, utils.rs) ===
            Method::new("_evaluate_res_domain", utils::_evaluate_res_domain),
            Method::new("_evaluate_res_ids", utils::_evaluate_res_ids),
            Method::new("_set_value_from_template", utils::_set_value_from_template),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailComposeMessageMethods)]
}

#[cfg(test)]
#[path = "mail_compose_message_2/tests.rs"]
mod tests;
