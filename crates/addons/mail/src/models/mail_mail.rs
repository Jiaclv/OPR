//! Port of `odoo/addons/mail/models/mail_mail.py` (unit mail-mdl-mail_mail):
//! `MailMail` (`mail.mail`), the model holding RFC2822 email messages to send,
//! with the facilities to queue and send new email messages.
//!
//! The method bodies live in the submodules next to this file: `computes`
//! (the access domain, the defaults, the compute methods and the CRUD
//! overrides), `queue` (the user actions, the queue processing, the
//! post-processing after sending and the notification helpers), `outgoing`
//! (the outgoing-body / outgoing-list preparation and the mail-server
//! filtering) and `send` (the sending loop and the batching by sending
//! configuration).
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod mail_mail`, which makes implicit
//! submodule resolution look next to the including file instead of next to
//! this one. With the explicit paths both the unit crate and the real crate
//! (`src/models.rs` doing a plain `pub mod mail_mail;`) resolve the same
//! files.

#[path = "mail_mail/computes.rs"]
pub mod computes;
#[path = "mail_mail/outgoing.rs"]
pub mod outgoing;
#[path = "mail_mail/queue.rs"]
pub mod queue;
#[path = "mail_mail/send.rs"]
pub mod send;

#[cfg(test)]
#[path = "mail_mail/tests.rs"]
mod tests;

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// Module constants and the selection tables
// ---------------------------------------------------------------------------

/// `_UNFOLLOW_REGEX` (mail_mail.py:25): the unfollow span of the
/// notification layouts, removed from personalized bodies
/// (`re.DOTALL` -> the `(?s)` flag).
pub static UNFOLLOW_REGEX: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"(?s)<span\s*(t-if="show_unfollow")?\s*id="mail_unfollow".*?</span>"#)
        .expect("valid _UNFOLLOW_REGEX regex")
});

/// `_logger = logging.getLogger(__name__)` (mail_mail.py:24): the logger
/// name of the Python module (the port logs through the `log` crate).
pub const LOGGER_NAME: &str = "odoo.addons.mail.models.mail_mail";

/// The `selection` of `mail.message.message_type` (mail_message.py:228-238):
/// `message_type` is a related field, whose selection the registry does not
/// copy from the target field yet — transcribed here (see the status file;
/// INTEGRATION: read `mail.message.message_type`'s selection instead).
pub static MESSAGE_TYPE_SELECTION: &[(&str, &str)] = &[
    ("email", "Incoming Email"),
    ("comment", "Comment"),
    ("email_outgoing", "Outgoing Email"),
    ("notification", "System notification"),
    ("auto_comment", "Automated Targeted Notification"),
    ("out_of_office", "Out-of-office Message"),
    ("user_notification", "User Specific Notification"),
    ("tracking", "Tracking"),
];

/// The `selection` of `mail.mail.state` (mail_mail.py:79-85).
pub static STATE_SELECTION: &[(&str, &str)] = &[
    ("outgoing", "Outgoing"),
    ("sent", "Sent"),
    ("received", "Received"),
    ("exception", "Delivery Failed"),
    ("cancel", "Cancelled"),
];

/// The `selection` of `mail.mail.failure_type` (mail_mail.py:86-100).
pub static FAILURE_TYPE_SELECTION: &[(&str, &str)] = &[
    // generic
    ("unknown", "Unknown error"),
    // mail
    ("mail_spam", "Detected As Spam"),
    ("mail_email_invalid", "Invalid email address"),
    ("mail_email_missing", "Missing email"),
    ("mail_from_invalid", "Invalid from address"),
    ("mail_from_missing", "Missing from address"),
    ("mail_smtp", "Connection failed (outgoing mail server problem)"),
    // mass mode
    ("mail_bl", "Blacklisted Address"),
    ("mail_optout", "Opted Out"),
    ("mail_dup", "Duplicated Email"),
];

// ---------------------------------------------------------------------------
// Helpers shared by the submodules: the dynamic-call plumbing (a recordset
// travels through a dynamic call as ids, contract §13) and the local
// transcriptions of the `ir.mail_server` constants (unit base-ir-mail-server,
// not visible from a unit crate).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The ids of a recordset as the list of int `Value`s a domain leaf or an SQL
/// parameter carries.
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The `Value` a dynamic call returned, when it must carry one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(crate) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The `ir.mail_server` constants the send loop compares against
/// (ir_mail_server.py; transcribed from unit base-ir-mail-server —
/// INTEGRATION: use `odoo_addon_base::models::ir_mail_server::IrMailServer`).
pub mod ir_mail_server_constants {
    /// `IrMailServer.NO_VALID_RECIPIENT`.
    pub const NO_VALID_RECIPIENT: &str = "At least one valid recipient address should be \
         specified for outgoing emails (To/Cc/Bcc)";
    /// `IrMailServer.NO_FOUND_FROM`.
    pub const NO_FOUND_FROM: &str = "You must either provide a sender address explicitly or configure \
         using the combination of `mail.catchall.domain` and `mail.default.from` \
         ICPs, in the server configuration file or with the --email-from startup \
         parameter.";
    /// `IrMailServer.NO_FOUND_SMTP_FROM`.
    pub const NO_FOUND_SMTP_FROM: &str = "The Return-Path or From header is required for any outbound email";
    /// `IrMailServer.NO_VALID_FROM`.
    pub const NO_VALID_FROM: &str =
        "Malformed 'Return-Path' or 'From' address. It should contain one valid plain ASCII email";
}

/// `MailDeliveryException(...)`: the port has no delivery-failure variant in
/// `odoo::exceptions`; the error travels as an internal error carrying the
/// title and the message — the same mapping as the base unit's
/// `mail_delivery_exception` (see the status file, "For the integrator").
pub(crate) fn mail_delivery_exception(title: &str, msg: &str) -> OdooError {
    OdooError::internal(format!("{title}\n{msg}"))
}

// ---------------------------------------------------------------------------
// `MailMail` (mail_mail.py:28).
// ---------------------------------------------------------------------------

/// `class MailMail(models.Model)` (mail_mail.py:28): Model holding RFC2822
/// email messages to send. This model also provides facilities to queue and
/// send new email messages. `_name = 'mail.mail'`,
/// `_inherits = {'mail.message': 'mail_message_id'}`.
pub struct MailMail;

impl MailMail {
    /// `_check_inherits_access = False` (mail_mail.py:34): deletion of the
    /// `_inherits` parent does not require the parent-model access (the mail
    /// grants it through its own access rules). No `ModelMeta` slot yet —
    /// kept as an associated constant (see the status file).
    pub const CHECK_INHERITS_ACCESS: bool = false;
}

impl ModelDef for MailMail {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.mail")                    // _name
            .description("Outgoing Mail")              // _description
            .inherits(&[("mail.message", "mail_message_id")]) // _inherits
            .order("id desc")                          // _order
            .rec_name("subject")                       // _rec_name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // content
            FieldDef::many2one("mail_message_id", "mail.message")
                .string("Message")
                .required(true)
                .ondelete("cascade")
                .index(true)
                .bypass_search_access(true),
            FieldDef::integer("mail_message_id_int")
                .compute("_compute_mail_message_id_int")
                .compute_sudo(true),
            // `message_type = fields.Selection(related='mail_message_id.message_type',
            //  inherited=True, default='email_outgoing')` — `inherited=True` is
            // the flag `_add_inherited_fields` sets (the port derives it from
            // the related path); the selection is transcribed above.
            FieldDef::selection("message_type", SelectionSpec::Static(message_type_selection()))
                .related("mail_message_id.message_type")
                .default(v!("email_outgoing")),
            FieldDef::text("body_html").string("Text Contents").help("Rich-text/HTML message"),
            FieldDef::html("body_content")
                .string("Rich-text Contents")
                .sanitize(odoo_orm::fields::SanitizeSpec::Bool(true))
                .compute("_compute_body_content")
                .search("_search_body_content"),
            FieldDef::text("references")
                .string("References")
                .help("Message references, such as identifiers of previous messages")
                .readonly(true),
            FieldDef::text("headers").string("Headers").copy(false),
            FieldDef::integer("restricted_attachment_count")
                .string("Restricted attachments")
                .compute("_compute_restricted_attachments"),
            FieldDef::many2many("unrestricted_attachment_ids", "ir.attachment", "", "", "")
                .string("Unrestricted Attachments")
                .compute("_compute_restricted_attachments")
                .inverse("_inverse_unrestricted_attachment_ids"),
            // Auto-detected based on create() - if 'mail_message_id' was passed then this mail is a notification
            // and during unlink() we will not cascade delete the parent and its attachments
            FieldDef::boolean("is_notification")
                .string("Notification Email")
                .help("Mail has been created to notify people of an existing mail.message"),
            // recipients: include inactive partners (they may have been archived after
            // the message was sent, but they should remain visible in the relation)
            // note that email_{cc,to} are different from mail.message fields as mail.mail
            // are also used for outgoing emails sharing the same mail_message_id but with
            // different recipients
            FieldDef::text("email_to").string("To").help("Message recipients (emails)"),
            FieldDef::char("email_cc").string("Cc").help("Carbon copy message recipients"),
            FieldDef::many2many("recipient_ids", "res.partner", "", "", "")
                .string("To (Partners)")
                .context(vals! {"active_test": false}),
            FieldDef::many2many(
                "recipient_cc_ids",
                "res.partner",
                "mail_mail_res_partner_cc_rel",
                "mail_mail_id",
                "res_partner_id",
            )
            .string("Cc (Partners)")
            .context(vals! {"active_test": false}),
            // process
            FieldDef::selection("state", SelectionSpec::Static(state_selection()))
                .string("Status")
                .readonly(true)
                .copy(false)
                .default(v!("outgoing")),
            FieldDef::selection("failure_type", SelectionSpec::Static(failure_type_selection()))
                .string("Failure type"),
            FieldDef::text("failure_reason")
                .string("Failure Reason")
                .readonly(true)
                .copy(false)
                .help(
                    "Failure reason. This is usually the exception thrown by the email server, stored to ease the debugging of mailing issues.",
                ),
            FieldDef::boolean("auto_delete").string("Auto Delete").help(
                "This option permanently removes any track of email after it's been sent, including from the Technical menu in the Settings, in order to preserve storage space of your Odoo database.",
            ),
            FieldDef::datetime("scheduled_date").string("Scheduled Send Date").help(
                "If set, the queue manager will send the email after the date. If not set, the email will be send as soon as possible. Unless a timezone is specified, it is considered as being in UTC timezone.",
            ),
            FieldDef::many2one("fetchmail_server_id", "fetchmail.server")
                .string("Inbound Mail Server")
                .readonly(true)
                .index(odoo_orm::fields::IndexSpec::BTreeNotNull),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_access_domain", computes::_access_domain),
            // @api.model
            Method::new("default_get", computes::default_get).model(),
            Method::new("_post_model_setup__", computes::_post_model_setup__),
            // @api.constrains('mail_message_id', 'mail_server_id')
            Method::new("_check_mail_server_id", computes::_check_mail_server_id)
                .constrains(&["mail_message_id", "mail_server_id"]),
            Method::new("_compute_body_content", computes::_compute_body_content),
            Method::new("_compute_mail_message_id_int", computes::_compute_mail_message_id_int),
            // @api.depends('attachment_ids')
            Method::new("_compute_restricted_attachments", computes::_compute_restricted_attachments)
                .depends(&["attachment_ids"]),
            Method::new(
                "_inverse_unrestricted_attachment_ids",
                computes::_inverse_unrestricted_attachment_ids,
            ),
            Method::new("_search_body_content", computes::_search_body_content),
            // @api.model_create_multi
            Method::new("create", computes::create).create_multi(),
            Method::new("write", computes::write),
            Method::new("unlink", computes::unlink),
            // @api.autovacuum
            Method::new("_gc_canceled_mail_mail", computes::_gc_canceled_mail_mail).autovacuum(false),
            // USER ACTIONS
            Method::new("action_retry", queue::action_retry),
            Method::new("action_open_document", queue::action_open_document),
            Method::new("mark_outgoing", queue::mark_outgoing),
            Method::new("cancel", queue::cancel),
            // @api.model
            Method::new("process_email_queue", queue::process_email_queue).model(),
            Method::new("_postprocess_sent_message", queue::_postprocess_sent_message),
            Method::new("_parse_scheduled_datetime", queue::_parse_scheduled_datetime),
            // @api.model
            Method::new("_estimate_email_size", outgoing::_estimate_email_size).model(),
            Method::new("_filter_mail_mail_servers", outgoing::_filter_mail_mail_servers),
            Method::new("_prepare_outgoing_body", outgoing::_prepare_outgoing_body),
            Method::new(
                "_transform_mention_links_for_email",
                outgoing::_transform_mention_links_for_email,
            ),
            Method::new("_personalize_outgoing_body", outgoing::_personalize_outgoing_body),
            Method::new("_prepare_outgoing_list", outgoing::_prepare_outgoing_list),
            Method::new("_split_by_mail_configuration", send::_split_by_mail_configuration),
            Method::new("_split_by_delayed_batch", send::_split_by_delayed_batch),
            Method::new("send_after_commit", queue::send_after_commit),
            Method::new("send", send::send),
            Method::new("action_send_and_close", queue::action_send_and_close),
            Method::new("_send", send::_send),
            // Mail -> Notification Helpers
            Method::new("_get_notification_values", queue::_get_notification_values),
            Method::new("_get_notification_status", queue::_get_notification_status),
        ]
    }
}

/// The `MESSAGE_TYPE_SELECTION` table as the `SelectionSpec` list.
fn message_type_selection() -> Vec<(String, String)> {
    MESSAGE_TYPE_SELECTION.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
}

/// The `STATE_SELECTION` table as the `SelectionSpec` list.
fn state_selection() -> Vec<(String, String)> {
    STATE_SELECTION.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
}

/// The `FAILURE_TYPE_SELECTION` table as the `SelectionSpec` list.
fn failure_type_selection() -> Vec<(String, String)> {
    FAILURE_TYPE_SELECTION.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailMail)]
}
