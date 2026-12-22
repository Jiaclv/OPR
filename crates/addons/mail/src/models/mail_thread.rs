//! Port of `odoo/addons/mail/models/mail_thread.py` lines 1-73 and 76-183
//! (unit mail-mdl-mail_thread): the module constants, the `_Attachment`
//! namedtuple and the head of `class MailThread(models.AbstractModel)`
//! (`mail.thread`) — meta attributes, class attributes and every field.
//!
//! The methods of `mail.thread` are ported by the later units:
//! `mail_thread_2.rs` ports mail_thread.py:186-1576, `mail_thread_3.rs` /
//! `mail_thread_4.rs` / `mail_thread_5.rs` the rest of the file.
//!
//! Python class attributes with no `ModelMeta` equivalent yet (kept as the
//! associated constants below, for the integrator): `_mail_flat_thread`,
//! `_mail_thread_customer`, `_mail_post_access`, `_primary_email` and
//! `_CUSTOMER_HEADERS_LIMIT_COUNT`. The `encodings.aliases` monkey-patch of
//! mail_thread.py:69-73 is Python import machinery — dropped (see the status
//! file).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

/// `MAX_DIRECT_PUSH = 5` (mail_thread.py:64): the maximum number of web-push
/// notifications sent synchronously.
pub const MAX_DIRECT_PUSH: usize = 5;

/// `BAD_CONTENT_TYPES` (mail_thread.py:65): attachment content types replaced
/// by `application/octet-stream`.
pub const BAD_CONTENT_TYPES: &[&str] =
    &["binary/octet-stream", "*/*", "bin/plain", "drawing/x-dwf"];

/// `_Attachment = namedtuple('Attachment', ('fname', 'content', 'info'))`
/// (mail_thread.py:153): one attachment extracted from an incoming email.
#[derive(Clone, Debug)]
pub struct Attachment {
    /// the attachment field name (`fname`)
    pub fname: String,
    /// the binary content
    pub content: Value,
    /// extra information (the info dict of the attachment)
    pub info: Value,
}

/// `class MailThread(models.AbstractModel)` (mail_thread.py:76): meant to be
/// inherited by any model that needs to act as a discussion topic on which
/// messages can be attached. Public methods are prefixed with ``message_`` in
/// order to avoid name collisions with methods of the models that will
/// inherit from this class.
///
/// MailThread class options:
///
/// - `_mail_flat_thread`: if set to True, all messages without parent_id are
///   automatically attached to the first message posted on the resource. If
///   set to False, threads are supported and no parent is forced.
/// - `_mail_post_access`: required document access when posting on the
///   document. Defaults to 'write'.
/// - `_mail_thread_customer`: if set to True, consider this model has a
///   strong tie with the customer (found using '_mail_get_customer').
pub struct MailThread;

impl MailThread {
    /// `_mail_flat_thread = True` (mail_thread.py:146): link orphan messages
    /// to the first message.
    pub const MAIL_FLAT_THREAD: bool = true;
    /// `_mail_thread_customer = False` (mail_thread.py:147): subscribe the
    /// customer when being in post recipients.
    pub const MAIL_THREAD_CUSTOMER: bool = false;
    /// `_mail_post_access = 'write'` (mail_thread.py:148): access required on
    /// the document to post on it.
    pub const MAIL_POST_ACCESS: &'static str = "write";
    /// `_primary_email = 'email'` (mail_thread.py:149): must be set for the
    /// models that can be created by alias.
    pub const PRIMARY_EMAIL: &'static str = "email";
    /// `_CUSTOMER_HEADERS_LIMIT_COUNT = 50` (mail_thread.py:151).
    pub const CUSTOMER_HEADERS_LIMIT_COUNT: usize = 50;
}

impl ModelDef for MailThread {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'mail.thread'`, `_description = 'Email Thread'`,
        // `_inherit = ['bus.listener.mixin', 'mail.track.mixin']` — the
        // `_name` is kept (the redefinition case of contract §4).
        ModelMeta {
            inherit: vec!["bus.listener.mixin".into(), "mail.track.mixin".into()],
            ..ModelMeta::new("mail.thread")            // _name
                .description("Email Thread")            // _description
                .abstract_()                            // models.AbstractModel
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::boolean("message_is_follower")
                .string("Is Follower")
                .compute("_compute_message_is_follower")
                .search("_search_message_is_follower"),
            FieldDef::one2many("message_follower_ids", "mail.followers", "res_id")
                .string("Followers")
                .groups("base.group_user"),
            FieldDef::many2many("message_partner_ids", "res.partner", "", "", "")
                .string("Followers (Partners)")
                .compute("_compute_message_partner_ids")
                .inverse("_inverse_message_partner_ids")
                .search("_search_message_partner_ids"),
            FieldDef::one2many("message_ids", "mail.message", "res_id")
                .string("Messages")
                // `domain=lambda self: [('message_type', '!=',
                // 'user_notification')]` — the lambda ignores ``self`` and
                // returns this constant domain.
                .domain(v!([v!(["message_type", "!=", "user_notification"])]))
                .bypass_search_access(true),
            FieldDef::boolean("has_message")
                .compute("_compute_has_message")
                .search("_search_has_message")
                .store(false),
            FieldDef::boolean("message_needaction")
                .string("Action Needed")
                .compute("_compute_message_needaction")
                .search("_search_message_needaction")
                .help("If checked, new messages require your attention."),
            FieldDef::integer("message_needaction_counter")
                .string("Number of Actions")
                .compute("_compute_message_needaction")
                .help("Number of messages requiring action"),
            FieldDef::boolean("message_has_error")
                .string("Message Delivery error")
                .compute("_compute_message_has_error")
                .search("_search_message_has_error")
                .help("If checked, some messages have a delivery error."),
            FieldDef::integer("message_has_error_counter")
                .string("Number of errors")
                .compute("_compute_message_has_error")
                .help("Number of messages with delivery error"),
            FieldDef::integer("message_attachment_count")
                .string("Attachment Count")
                .compute("_compute_message_attachment_count")
                .groups("base.group_user"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        // every `def` of the Python class lies after line 183: the methods
        // are registered by the later units (`mail_thread_2.rs`, ...).
        Vec::new()
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailThread)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let thread = MailThread;
        assert_eq!(thread.module(), "mail");
        let meta = thread.meta();
        // _name / _description / abstract / _inherit
        assert_eq!(meta.name.as_deref(), Some("mail.thread"));
        assert_eq!(meta.description.as_deref(), Some("Email Thread"));
        assert!(meta.abstract_);
        assert_eq!(
            meta.inherit,
            vec!["bus.listener.mixin".to_string(), "mail.track.mixin".to_string()]
        );
        // the class attributes kept as associated constants
        assert_eq!(MailThread::MAIL_FLAT_THREAD, true);
        assert_eq!(MailThread::MAIL_THREAD_CUSTOMER, false);
        assert_eq!(MailThread::MAIL_POST_ACCESS, "write");
        assert_eq!(MailThread::PRIMARY_EMAIL, "email");
        assert_eq!(MailThread::CUSTOMER_HEADERS_LIMIT_COUNT, 50);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailThread.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "message_is_follower",
                "message_follower_ids",
                "message_partner_ids",
                "message_ids",
                "has_message",
                "message_needaction",
                "message_needaction_counter",
                "message_has_error",
                "message_has_error_counter",
                "message_attachment_count",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // message_is_follower: Boolean('Is Follower', compute, search)
        let is_follower = field("message_is_follower");
        assert_eq!(is_follower.string.as_deref(), Some("Is Follower"));
        assert_eq!(is_follower.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_message_is_follower"));
        assert_eq!(is_follower.search.as_ref().and_then(|s| s.as_name()), Some("_search_message_is_follower"));
        let xml_ids = |f: &FieldDef| match &f.groups {
            Some(odoo_orm::fields::GroupsSpec::XmlIds(xml_ids)) => xml_ids.clone(),
            _ => String::new(),
        };
        // message_follower_ids: one2many(mail.followers, res_id), group-limited
        let follower_ids = field("message_follower_ids");
        assert_eq!(follower_ids.comodel(), Some("mail.followers"));
        assert_eq!(xml_ids(follower_ids), "base.group_user");
        // message_partner_ids: many2many(res.partner) with compute/inverse/search
        let partner_ids = field("message_partner_ids");
        assert_eq!(partner_ids.comodel(), Some("res.partner"));
        assert_eq!(partner_ids.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_message_partner_ids"));
        assert_eq!(partner_ids.inverse.as_ref().and_then(|i| i.as_name()), Some("_inverse_message_partner_ids"));
        assert_eq!(partner_ids.search.as_ref().and_then(|s| s.as_name()), Some("_search_message_partner_ids"));
        // message_ids: one2many(mail.message, res_id) with the constant
        // domain of the Python lambda and bypass_search_access=True
        let message_ids = field("message_ids");
        assert_eq!(message_ids.comodel(), Some("mail.message"));
        let odoo_orm::fields::FieldArgs::One2many {
            domain,
            bypass_search_access,
            ..
        } = &message_ids.args
        else {
            panic!("message_ids is a one2many");
        };
        assert_eq!(*bypass_search_access, Some(true));
        let odoo_orm::fields::DomainSpec::Static(domain) = domain else {
            panic!("the lambda domain is constant");
        };
        let leaf = domain.as_slice().unwrap_or_default().first();
        assert_eq!(
            leaf.map(Value::py_repr).unwrap_or_default(),
            // the port's list form of `('message_type', '!=', 'user_notification')`
            "['message_type', '!=', 'user_notification']"
        );
        // has_message: non-stored computed boolean with a search method
        let has_message = field("has_message");
        assert_eq!(has_message.store, Some(false));
        // the needaction fields share one compute method
        let needaction = field("message_needaction");
        assert_eq!(needaction.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_message_needaction"));
        let counter = field("message_needaction_counter");
        assert_eq!(counter.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_message_needaction"));
        // message_attachment_count is group-limited too
        assert_eq!(xml_ids(field("message_attachment_count")), "base.group_user");
    }

    #[test]
    fn test_module_constants() {
        // MAX_DIRECT_PUSH (mail_thread.py:64)
        assert_eq!(MAX_DIRECT_PUSH, 5);
        // BAD_CONTENT_TYPES (mail_thread.py:65)
        assert_eq!(
            BAD_CONTENT_TYPES,
            &["binary/octet-stream", "*/*", "bin/plain", "drawing/x-dwf"]
        );
    }

    #[test]
    fn test_defs_lists_mail_thread() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().name.as_deref(), Some("mail.thread"));
        // an abstract model registers no method here (defs live in the later
        // units of the file)
        assert!(MailThread.methods().is_empty());
    }
}
