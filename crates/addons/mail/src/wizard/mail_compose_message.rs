//! Port of `odoo/addons/mail/wizard/mail_compose_message.py` lines 1-1477
//! (unit mail-wiz-mail_compose_message): the class head of
//! `MailComposeMessage` (`mail.compose.message`) — the meta, the module-level
//! `_reopen` helper, all the fields and the methods whose `def` lies between
//! line 50 (`default_get`) and line 1477 (the end of
//! `_prepare_mail_values_rendered`). The methods of the rest of the file are
//! the `mail_compose_message_2.rs` unit.
//!
//! The bodies live in the submodules next to this file: `shared` (the
//! `_reopen` action helper, the `Value`-boundary plumbing and the local ports
//! of the two `mail.tools` helpers), `computes` (the constraint checkers, the
//! computes and the mixin overrides, mail_compose_message.py:50-759),
//! `actions` (the autovacuum GC, the schedule/update/send actions and the
//! template-saving actions, :765-1043) and `values` (the mail values
//! generation, :1049-1477).
//!
//! The wizard is a `models.TransientModel` inheriting `mail.composer.mixin`;
//! the recordsets of the `mail_values_all` dicts travel through the dynamic
//! calls as ids and the dicts themselves as `Object`s keyed by the decimal
//! string of the res_ids (the convention of the mail_template unit, whose
//! `_generate_template` results this wizard consumes).

#[path = "mail_compose_message/shared.rs"]
pub mod shared;
#[path = "mail_compose_message/computes.rs"]
pub mod computes;
#[path = "mail_compose_message/actions.rs"]
pub mod actions;
#[path = "mail_compose_message/values.rs"]
pub mod values;

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

/// `class MailComposeMessage(models.TransientModel)` (mail_compose_message.py:33):
/// Generic message composition wizard. You may inherit from this wizard
/// at model and view levels to provide specific features.
///
/// The behavior of the wizard depends on the composition_mode field:
///
/// - 'comment': post on a record.
/// - 'mass_mail': wizard in mass mailing mode where the mail details can
///   contain template placeholders that will be merged with actual data
///   before being sent to each recipient.
pub struct MailComposeMessage;

impl MailComposeMessage {
    /// `_batch_size = 50` (mail_compose_message.py:48): the default batch size
    /// of the mass-mailing loop (overridable through `mail.batch_size`).
    pub const BATCH_SIZE: i64 = 50;
}

impl ModelDef for MailComposeMessage {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // `_inherit = ['mail.composer.mixin']` kept with `_name` (the
            // redefinition case of contract §4)
            inherit: vec!["mail.composer.mixin".to_string()],
            ..ModelMeta::new("mail.compose.message") // _name
                .description("Email composition wizard") // _description
                .transient()                             // models.TransientModel
                .log_access(true)                        // _log_access
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // content
            // subject = fields.Char('Subject', compute='_compute_subject',
            //                       readonly=False, store=True)
            FieldDef::char("subject")
                .string("Subject")
                .compute("_compute_subject")
                .readonly(false)
                .store(true),
            FieldDef::char("subject_placeholder")
                .string("Subject Placeholder")
                .compute("_compute_subject_placeholder"),
            // body = fields.Html('Contents', render_engine='qweb',
            //                    render_options={'post_process': True},
            //                    sanitize_style=True, compute='_compute_body',
            //                    readonly=False, store=True)
            // — the `render_engine='qweb'` parameter has no `FieldDef`
            // counterpart (the same skip as the mail.composer.mixin unit).
            FieldDef::html("body")
                .string("Contents")
                .compute("_compute_body")
                .readonly(false)
                .store(true)
                .html_option("post_process", true)
                .html_option("sanitize_style", true),
            FieldDef::many2one("parent_id", "mail.message")
                .string("Parent Message")
                .ondelete("set null"),
            FieldDef::many2one("template_id", "mail.template").string("Use template").domain(DomainSpec::from(
                "[('model', '=', model), '|', ('user_id','=', False), ('user_id', '=', uid)]",
            )),
            // attachment_ids = fields.Many2many('ir.attachment',
            //     'mail_compose_message_ir_attachments_rel', 'wizard_id',
            //     'attachment_id', string='Attachments', ...)
            FieldDef::many2many(
                "attachment_ids",
                "ir.attachment",
                "mail_compose_message_ir_attachments_rel",
                "wizard_id",
                "attachment_id",
            )
            .string("Attachments")
            .compute("_compute_attachment_ids")
            .readonly(false)
            .store(true)
            .bypass_search_access(true),
            FieldDef::html("attachment_links").string("Attachment links").compute("_compute_attachment_links"),
            FieldDef::char("attachment_links_info").compute("_compute_attachment_links"),
            FieldDef::char("email_layout_xmlid")
                .string("Email Notification Layout")
                .compute("_compute_email_layout_xmlid")
                .readonly(false)
                .store(true)
                .copy(false)
                .compute_sudo(false),
            FieldDef::boolean("email_notification_allow_header").default(v!(true)),
            FieldDef::boolean("email_add_signature")
                .string("Add signature")
                .compute("_compute_email_add_signature")
                .readonly(false)
                .store(true),
            // origin
            FieldDef::char("email_from")
                .string("From")
                .compute("_compute_authorship")
                .readonly(false)
                .store(true)
                .compute_sudo(false)
                .help(
                    "Email address of the sender. This field is set when no matching partner is found and replaces the author_id field in the chatter.",
                ),
            FieldDef::many2one("author_id", "res.partner")
                .string("Author")
                .compute("_compute_authorship")
                .readonly(false)
                .store(true)
                .compute_sudo(false)
                .help(
                    "Author of the message. If not set, email_from may hold an email address that did not match any partner.",
                ),
            // composition
            FieldDef::selection(
                "composition_mode",
                SelectionSpec::Static(vec![
                    ("comment".into(), "Post on a document".into()),
                    ("mass_mail".into(), "Email Mass Mailing".into()),
                ]),
            )
            .string("Composition mode")
            .default(v!("comment")),
            // more than 1 record (raw source)
            FieldDef::boolean("composition_batch")
                .string("Batch composition")
                .compute("_compute_composition_batch"),
            // mainly used for view in specific comment modes
            FieldDef::selection(
                "composition_comment_option",
                SelectionSpec::Static(vec![
                    ("reply_all".into(), "Reply-All".into()),
                    ("forward".into(), "Forward".into()),
                ]),
            )
            .string("Comment Options"),
            FieldDef::char("model")
                .string("Related Document Model")
                .compute("_compute_model")
                .readonly(false)
                .store(true),
            FieldDef::boolean("model_is_thread").string("Thread-Enabled").compute("_compute_model_is_thread"),
            FieldDef::text("res_ids")
                .string("Related Document IDs")
                .compute("_compute_res_ids")
                .readonly(false)
                .store(true),
            FieldDef::text("res_domain").string("Active domain"),
            FieldDef::many2one("res_domain_user_id", "res.users")
                .string("Responsible")
                .help("Used as context used to evaluate composer domain"),
            // useful only in monorecord comment mode
            FieldDef::many2one("record_alias_domain_id", "mail.alias.domain")
                .string("Alias Domain")
                .compute("_compute_record_environment")
                .readonly(false)
                .store(true),
            // useful only in monorecord comment mode
            FieldDef::many2one("record_company_id", "res.company")
                .string("Company")
                .compute("_compute_record_environment")
                .readonly(false)
                .store(true),
            // characteristics
            FieldDef::selection(
                "message_type",
                SelectionSpec::Static(vec![
                    ("auto_comment".into(), "Automated Targeted Notification".into()),
                    ("comment".into(), "Comment".into()),
                    ("notification".into(), "System notification".into()),
                ]),
            )
            .string("Type")
            .required(true)
            .default(v!("comment"))
            .help(
                "Message type: email for email message, notification for system message, comment for other messages such as user replies",
            ),
            FieldDef::many2one("subtype_id", "mail.message.subtype")
                .string("Subtype")
                .ondelete("set null")
                .compute("_compute_subtype_id")
                .readonly(false)
                .store(true),
            FieldDef::boolean("subtype_is_log").string("Is a log").compute("_compute_subtype_is_log"),
            FieldDef::many2one("mail_activity_type_id", "mail.activity.type")
                .string("Mail Activity Type")
                .ondelete("set null"),
            // destination
            FieldDef::char("reply_to")
                .string("Reply To")
                .compute("_compute_reply_to")
                .readonly(false)
                .store(true)
                .compute_sudo(false)
                .help("Reply email address. Setting the reply_to bypasses the automatic thread creation."),
            FieldDef::boolean("reply_to_force_new")
                .string("Considers answers as new thread")
                .compute("_compute_reply_to_force_new")
                .readonly(false)
                .store(true)
                .help("Manage answers as new incoming emails instead of replies going to the same thread."),
            FieldDef::selection(
                "reply_to_mode",
                SelectionSpec::Static(vec![
                    ("update".into(), "Store email and replies in the chatter of each record".into()),
                    ("new".into(), "Collect replies on a specific email address".into()),
                ]),
            )
            .string("Replies")
            .compute("_compute_reply_to_mode")
            .inverse("_inverse_reply_to_mode")
            .help(
                "Original Discussion: Answers go in the original document discussion thread. \n Another Email Address: Answers go to the email address mentioned in the tracking message-id instead of original document discussion thread. \n This has an impact on the generated message-id.",
            ),
            // recipients
            FieldDef::boolean("partner_cc_allowed")
                .string("Cc Usage Allowed")
                .compute("_compute_partner_cc_allowed")
                .store(true)
                .readonly(false),
            FieldDef::many2many(
                "partner_ids",
                "res.partner",
                "mail_compose_message_res_partner_rel",
                "wizard_id",
                "partner_id",
            )
            .string("Additional Contacts")
            .compute("_compute_recipient_partners")
            .readonly(false)
            .store(true),
            FieldDef::many2many(
                "partner_cc_ids",
                "res.partner",
                "mail_compose_message_res_partner_cc_rel",
                "wizard_id",
                "partner_id",
            )
            .string("Additional Cc contacts")
            .compute("_compute_recipient_partners")
            .readonly(false)
            .store(true),
            FieldDef::boolean("partner_ids_all_have_email").compute("_compute_partner_ids_all_have_email"),
            FieldDef::boolean("notified_bcc_contains_share")
                .string("Is an external partner follower of the document?")
                .compute("_compute_notified_bcc_contains_share"),
            // sending
            FieldDef::boolean("auto_delete")
                .string("Delete Emails")
                .compute("_compute_auto_delete")
                .readonly(false)
                .store(true)
                .compute_sudo(false)
                .help(
                    "This option permanently removes any track of email after it's been sent, including from the Technical menu in the Settings, in order to preserve storage space of your Odoo database.",
                ),
            FieldDef::boolean("auto_delete_keep_log")
                .string("Keep Message Copy")
                .compute("_compute_auto_delete_keep_log")
                .readonly(false)
                .store(true)
                .help("Keep a copy of the email content if emails are removed (mass mailing only)"),
            FieldDef::boolean("force_send")
                .string("Send mailing or notifications directly")
                .compute("_compute_force_send")
                .readonly(false)
                .store(true),
            FieldDef::many2one("mail_server_id", "ir.mail_server")
                .string("Outgoing mail server")
                .compute("_compute_mail_server_id")
                .readonly(false)
                .store(true)
                .compute_sudo(false),
            FieldDef::boolean("notify_author")
                .compute("_compute_notify_author")
                .readonly(false)
                .store(true),
            FieldDef::boolean("notify_author_mention")
                .compute("_compute_notify_author_mention")
                .readonly(false)
                .store(true),
            FieldDef::boolean("notify_skip_followers")
                .compute("_compute_notify_skip_followers")
                .readonly(false)
                .store(true),
            FieldDef::char("scheduled_date")
                .string("Scheduled Date")
                .compute("_compute_scheduled_date")
                .readonly(false)
                .store(true)
                .compute_sudo(false)
                .help(
                    "In comment mode: if set, postpone notifications sending. In mass mail mode: if sent, send emails after that date. This date is considered as being in UTC timezone.",
                ),
            FieldDef::boolean("use_exclusion_list")
                .string("Use Exclusion List")
                .default(v!(true))
                .copy(false)
                .help("Prevent sending messages to blacklisted contacts. Disable only when absolutely necessary."),
            // template generation
            FieldDef::char("template_name").string("Template Name"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("default_get", computes::default_get).model(),
            // @api.constrains('res_ids')
            Method::new("_check_res_ids", computes::_check_res_ids).constrains(&["res_ids"]),
            // @api.constrains('res_domain')
            Method::new("_check_res_domain", computes::_check_res_domain).constrains(&["res_domain"]),
            // @api.depends('composition_mode', 'model', 'parent_id', 'res_domain', 'res_ids', 'template_id')
            Method::new("_compute_subject", computes::_compute_subject).depends(&[
                "composition_mode",
                "model",
                "parent_id",
                "res_domain",
                "res_ids",
                "template_id",
            ]),
            // @api.depends('composition_mode', 'model', 'res_domain', 'res_ids')
            Method::new("_compute_subject_placeholder", computes::_compute_subject_placeholder)
                .depends(&["composition_mode", "model", "res_domain", "res_ids"]),
            // @api.depends('composition_mode', 'model', 'res_domain', 'res_ids', 'template_id')
            Method::new("_compute_body", computes::_compute_body)
                .depends(&["composition_mode", "model", "res_domain", "res_ids", "template_id"]),
            // @api.depends('composition_mode', 'model', 'res_domain', 'res_ids', 'template_id')
            Method::new("_compute_attachment_ids", computes::_compute_attachment_ids)
                .depends(&["composition_mode", "model", "res_domain", "res_ids", "template_id"]),
            // @api.depends('attachment_ids', 'body')
            Method::new("_compute_attachment_links", computes::_compute_attachment_links)
                .depends(&["attachment_ids", "body"]),
            // @api.depends('template_id')
            Method::new("_compute_email_add_signature", computes::_compute_email_add_signature)
                .depends(&["template_id"]),
            // @api.depends('template_id')
            Method::new("_compute_email_layout_xmlid", computes::_compute_email_layout_xmlid)
                .depends(&["template_id"]),
            // @api.depends('composition_mode', 'email_from', 'model', 'res_domain', 'res_ids', 'template_id')
            Method::new("_compute_authorship", computes::_compute_authorship).depends(&[
                "composition_mode",
                "email_from",
                "model",
                "res_domain",
                "res_ids",
                "template_id",
            ]),
            // @api.depends('res_domain', 'res_ids')
            Method::new("_compute_composition_batch", computes::_compute_composition_batch)
                .depends(&["res_domain", "res_ids"]),
            // @api.depends('composition_mode', 'parent_id')
            Method::new("_compute_model", computes::_compute_model).depends(&["composition_mode", "parent_id"]),
            // @api.depends('model')
            Method::new("_compute_model_is_thread", computes::_compute_model_is_thread).depends(&["model"]),
            // @api.depends('composition_mode', 'parent_id')
            Method::new("_compute_res_ids", computes::_compute_res_ids).depends(&["composition_mode", "parent_id"]),
            // @api.depends('composition_mode', 'model', 'res_domain', 'res_ids')
            Method::new("_compute_record_environment", computes::_compute_record_environment)
                .depends(&["composition_mode", "model", "res_domain", "res_ids"]),
            // @api.depends('composition_mode')
            Method::new("_compute_subtype_id", computes::_compute_subtype_id).depends(&["composition_mode"]),
            // @api.depends('subtype_id')
            Method::new("_compute_subtype_is_log", computes::_compute_subtype_is_log).depends(&["subtype_id"]),
            // @api.depends('composition_mode', 'model', 'res_domain', 'res_ids', 'template_id')
            Method::new("_compute_reply_to", computes::_compute_reply_to)
                .depends(&["composition_mode", "model", "res_domain", "res_ids", "template_id"]),
            // @api.depends('model', 'reply_to')
            Method::new("_compute_reply_to_force_new", computes::_compute_reply_to_force_new)
                .depends(&["model", "reply_to"]),
            // @api.depends('reply_to_force_new')
            Method::new("_compute_reply_to_mode", computes::_compute_reply_to_mode).depends(&["reply_to_force_new"]),
            Method::new("_inverse_reply_to_mode", computes::_inverse_reply_to_mode),
            // @api.depends('partner_cc_ids')
            Method::new("_compute_partner_cc_allowed", computes::_compute_partner_cc_allowed)
                .depends(&["partner_cc_ids"]),
            // @api.depends('composition_mode', 'model', 'parent_id', 'res_domain', 'res_ids', 'subtype_id', 'template_id')
            Method::new("_compute_recipient_partners", computes::_compute_recipient_partners).depends(&[
                "composition_mode",
                "model",
                "parent_id",
                "res_domain",
                "res_ids",
                "subtype_id",
                "template_id",
            ]),
            // @api.depends('partner_ids', 'partner_cc_ids')
            Method::new("_compute_partner_ids_all_have_email", computes::_compute_partner_ids_all_have_email)
                .depends(&["partner_ids", "partner_cc_ids"]),
            // @api.depends('composition_batch', 'composition_mode', 'message_type', 'model', 'res_ids', 'subtype_id')
            Method::new("_compute_notified_bcc_contains_share", computes::_compute_notified_bcc_contains_share)
                .depends(&["composition_batch", "composition_mode", "message_type", "model", "res_ids", "subtype_id"]),
            // @api.depends('composition_mode', 'template_id')
            Method::new("_compute_auto_delete", computes::_compute_auto_delete)
                .depends(&["composition_mode", "template_id"]),
            // @api.depends('composition_mode', 'auto_delete')
            Method::new("_compute_auto_delete_keep_log", computes::_compute_auto_delete_keep_log)
                .depends(&["composition_mode", "auto_delete"]),
            // @api.depends('composition_mode', 'model', 'res_domain', 'res_ids')
            Method::new("_compute_force_send", computes::_compute_force_send)
                .depends(&["composition_mode", "model", "res_domain", "res_ids"]),
            // @api.depends('template_id')
            Method::new("_compute_mail_server_id", computes::_compute_mail_server_id).depends(&["template_id"]),
            // @api.depends('composition_mode')
            Method::new("_compute_notify_author", computes::_compute_notify_author).depends(&["composition_mode"]),
            // @api.depends('composition_mode')
            Method::new("_compute_notify_author_mention", computes::_compute_notify_author_mention)
                .depends(&["composition_mode"]),
            // @api.depends('composition_mode', 'composition_comment_option')
            Method::new("_compute_notify_skip_followers", computes::_compute_notify_skip_followers)
                .depends(&["composition_mode", "composition_comment_option"]),
            // @api.depends('composition_mode', 'model', 'res_ids', 'template_id')
            Method::new("_compute_scheduled_date", computes::_compute_scheduled_date)
                .depends(&["composition_mode", "model", "res_ids", "template_id"]),
            // Overrides of mail.compose.mixin — @api.depends('template_id')
            Method::new("_compute_lang", computes::_compute_lang).depends(&["template_id"]),
            // Overrides of mail.render.mixin — @api.depends('model')
            Method::new("_compute_render_model", computes::_compute_render_model).depends(&["model"]),
            // the mixin override carries `@api.depends('template_id', 'is_mail_template_editor')`;
            // the wizard override has no decorator of its own
            Method::new("_compute_can_edit_body", computes::_compute_can_edit_body),
            // the BaseModel method is @api.private; the override keeps it
            Method::new("_compute_field_value", computes::_compute_field_value).private(),
            // ------------------------------------------------------------
            // CRUD / ORM
            // ------------------------------------------------------------
            // @api.autovacuum
            Method::new("_gc_lost_attachments", actions::_gc_lost_attachments).autovacuum(true),
            // ------------------------------------------------------------
            // ACTIONS
            // ------------------------------------------------------------
            Method::new("action_schedule_message", actions::action_schedule_message),
            Method::new(
                "_prepare_schedule_message_post_values",
                actions::_prepare_schedule_message_post_values,
            ),
            Method::new("_action_schedule_message", actions::_action_schedule_message),
            Method::new("action_update_message", actions::action_update_message),
            Method::new("action_send_mail", actions::action_send_mail),
            Method::new("_action_send_mail", actions::_action_send_mail),
            Method::new("_get_body_with_full_composer_marker", actions::_get_body_with_full_composer_marker),
            Method::new("_action_send_mail_comment", actions::_action_send_mail_comment),
            Method::new("_action_send_mail_mass_mail", actions::_action_send_mail_mass_mail),
            Method::new(
                "_generate_mail_notification_values",
                actions::_generate_mail_notification_values,
            ),
            Method::new("open_template_creation_wizard", actions::open_template_creation_wizard),
            Method::new("create_mail_template", actions::create_mail_template),
            Method::new("cancel_save_template", actions::cancel_save_template),
            // ------------------------------------------------------------
            // RENDERING / VALUES GENERATION
            // ------------------------------------------------------------
            Method::new("_invalid_email_state", values::_invalid_email_state),
            Method::new("_prepare_mail_values", values::_prepare_mail_values),
            Method::new("_manage_mail_values", values::_manage_mail_values),
            Method::new("_prepare_mail_values_static", values::_prepare_mail_values_static),
            Method::new("_prepare_mail_values_dynamic", values::_prepare_mail_values_dynamic),
            Method::new("_prepare_mail_values_rendered", values::_prepare_mail_values_rendered),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailComposeMessage)]
}

#[cfg(test)]
#[path = "mail_compose_message/tests.rs"]
mod tests;
