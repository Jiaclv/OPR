//! Port of `odoo/addons/mail/models/mail_message.py` lines 100-1600 (unit
//! mail-mdl-mail_message_2): the `MailMessage` class (`mail.message`) — its
//! meta attributes, its fields and every method whose `def` lies in this
//! range. The method bodies live in the submodules next to this file:
//! `computes` (defaults, computes and field searches), `search` (the `_search`
//! access filter and the query-based access filter), `crud` (create/write/
//! unlink/export), `discuss` (the discuss API actions), `store` (the
//! `Store`-driven methods) and `tools` (the helpers of the TOOLS section).
//!
//! Python class attributes with no `ModelMeta` equivalent (kept here for the
//! integrator): `_access_domain_heavy = True` (mail_message.py:157). The
//! per-field `allow_sudo_search=True` parameter (whitelisted by
//! `_valid_field_parameter`) is carried by `FieldDef::allow_sudo_search` and
//! read by `allow_sudo_search` — the transcribed
//! `ir_attachment.allow_sudo_search` of the shared helpers below. The
//! `_valid_field_parameter` override itself (mail_message.py:159) is folded
//! into `FieldDef::valid_field_parameter` by the ORM port and is not
//! registered.

#[path = "mail_message_2/computes.rs"]
mod computes;
#[path = "mail_message_2/crud.rs"]
mod crud;
#[path = "mail_message_2/discuss.rs"]
mod discuss;
#[path = "mail_message_2/search.rs"]
mod search;
#[path = "mail_message_2/store.rs"]
mod store;
#[path = "mail_message_2/tools.rs"]
mod tools;

use std::collections::HashSet;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields::{FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::models_fields_access::NO_ACCESS;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_orm::table_objects::TableObject;

// ---------------------------------------------------------------------------
// Shared helpers (the dynamic-call plumbing, same shapes as the sibling
// units): a recordset travels through a dynamic call as ids, contract §13.
// ---------------------------------------------------------------------------

/// The value of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(recs) => rec_ids_value(&recs)
            .map_err(|err| OdooError::internal(format!("{what}: {err}"))),
    }
}

/// The recordset of a `Ret`, for the dynamic calls that return one.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::Value(ref value) if !value.is_truthy() => {
            // Python: a falsy result of a `returns='model'` method is an
            // empty recordset
            let _ = what;
            Err(OdooError::internal(format!("{what} returned False, not a recordset")))
        }
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value), as `browse` input.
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

/// The record ids a recordset stands for in a dynamic call (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(format!(
                    "cannot pass a not-yet-saved recordset of {} through a dynamic call",
                    recs.model_name(),
                )))
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The ids of a recordset as the list of int `Value`s a domain leaf or an SQL
/// parameter carries.
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// `("field", "operator", value)`: one legacy domain leaf, as the `Value` a
/// domain list carries (the `v!` literal form converts every element through
/// `Value::from`, which a `Value` element does not implement, so the dynamic
/// leaves go through this helper).
pub(crate) fn leaf(field: &str, operator: &str, value: impl Into<Value>) -> Value {
    Value::from_vec([Value::from(field), Value::from(operator), value.into()])
}

/// `{"key": value, ...}`: a `Value::Object` built from dynamic parts (same
/// `v!` restriction as [`leaf`]).
pub(crate) fn object_of<K: AsRef<str>>(pairs: impl IntoIterator<Item = (K, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key.as_ref().to_string(), value);
    }
    Value::Object(object)
}

/// The recordset a dynamic-call value stands for (ids read back on the given
/// comodel, the RPC shape of a recordset; a falsy value gives an empty one).
pub(crate) fn recs_of_value(value: &Value, model: &Records, comodel: &str) -> Records {
    model.env().model(comodel).browse(ids_of_value(value))
}

/// Python `recordset == other` (models.py:6125): the same model and the same
/// ids *as a set* — the environment is not part of the comparison (the port's
/// `PartialEq` is stronger, contract §6, so the mail.message comparisons that
/// cross environments — `message.author_id == user.partner_id` — go through
/// this helper instead).
pub(crate) fn records_ids_eq(a: &Records, b: &Records) -> bool {
    if a.model_name() != b.model_name() {
        return false;
    }
    let left: HashSet<&Id> = a.ids().iter().collect();
    let right: HashSet<&Id> = b.ids().iter().collect();
    left == right
}

/// `html.escape(search_term, quote=False)` (the stdlib call of
/// `_message_fetch`): escape `&`, `<` and `>`, but not the quotes.
pub(crate) fn html_escape_no_quotes(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The `(field_expr, operator, value)` triple of a condition, through its
/// legacy leaf form (the port's `DomainCondition` fields are crate-private).
/// Transcribed from `odoo_addon_base::models::ir_attachment::condition_triple`
/// (unit crate: the base crate is not a dependency of the generated unit
/// crate — its `odoo-orm` is a second crate instance, so the types clash).
/// INTEGRATION: use `odoo_addon_base::models::ir_attachment::condition_triple`.
pub(crate) fn condition_triple(cond: &odoo_orm::domains::DomainCondition) -> (String, String, Value) {
    let legacy = odoo_orm::domains::Domain::from(cond.clone()).iter_legacy();
    match legacy.first().and_then(Value::as_slice) {
        Some([field, operator, value]) => (
            field.as_str().unwrap_or_default().to_string(),
            operator.as_str().unwrap_or_default().to_string(),
            value.clone(),
        ),
        _ => (String::new(), String::new(), Value::Null),
    }
}

/// `allow_sudo_search(model, field_expr_or_order)` (ir_attachment.py:69):
/// whether every field of the comma-separated field expressions / order
/// allows searching with sudo (the `allow_sudo_search` flag of the field).
/// Transcribed from `odoo_addon_base::models::ir_attachment::allow_sudo_search`
/// (see [`condition_triple`]). An unknown field name raises like the Python
/// `model._fields[field_name]` subscript.
/// INTEGRATION: use `odoo_addon_base::models::ir_attachment::allow_sudo_search`.
pub(crate) fn allow_sudo_search(class: &ModelClass, field_expr_or_order: &str) -> OdooResult<bool> {
    if field_expr_or_order.is_empty() {
        return Ok(true);
    }
    for part in field_expr_or_order.split(',') {
        // field_expr, _, _ = part.lstrip().partition(' ')
        let field_expr = part.trim_start();
        let field_expr = field_expr.split_once(' ').map_or(field_expr, |(head, _)| head);
        // field_name, _, _ = field_expr.partition('.')
        let field_name = field_expr.split_once('.').map_or(field_expr, |(head, _)| head);
        if odoo_orm::models_write::MAGIC_COLUMNS.contains(&field_name) {
            continue;
        }
        match class.field(field_name) {
            Some(field) if field.allow_sudo_search => {}
            Some(_) => return Ok(false),
            None => return Err(OdooError::internal(format!("KeyError: {field_name:?}"))),
        }
    }
    Ok(true)
}

/// `condition_values(model, field_name, domain)` (ir_attachment.py:53): get
/// the values in the domain for a specific field name — the values appearing
/// in the `in` conditions that would be restricted to by the domain.
/// Transcribed from `odoo_addon_base::models::ir_attachment::condition_values`
/// (see [`condition_triple`]).
/// INTEGRATION: use `odoo_addon_base::models::ir_attachment::condition_values`.
pub(crate) async fn condition_values(
    model: &Records,
    field_name: &str,
    domain: &odoo_orm::domains::Domain,
) -> OdooResult<Option<Value>> {
    let domain = domain.optimize(model).await?;
    let mapped = domain.map_conditions(&mut |cond| {
        let (cond_field, cond_operator, _) = condition_triple(cond);
        if cond_field == field_name && cond_operator == "in" {
            odoo_orm::domains::Domain::from(cond.clone())
        } else {
            odoo_orm::domains::Domain::true_()
        }
    });
    let optimized = mapped.optimize(model).await?;
    Ok(optimized
        .iter_conditions()
        .first()
        .map(|condition| condition_triple(condition).2))
}

/// The field expressions of the conditions of a domain, in the order
/// `map_conditions` visits them (the legacy leaves of the domain and the
/// conditions are the same pre-order walk, so the k-th legacy triple is the
/// k-th condition). The `allow_sudo_search` / `field_expr` filters of
/// `_search` and `_search_res_access` are spelled with this helper, because
/// the closure of `Domain::map_conditions` cannot read the crate-private
/// fields of a `DomainCondition` from an addon crate.
pub(crate) fn condition_field_exprs(domain: &odoo_orm::domains::Domain) -> Vec<String> {
    domain
        .iter_legacy()
        .iter()
        .filter_map(|leaf| leaf.as_slice().and_then(|parts| parts.first()))
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

// ---------------------------------------------------------------------------
// `MailMessage` (mail_message.py:100).
// ---------------------------------------------------------------------------

/// `[(value, label), ...]` as the static selection of a field.
fn selection(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(
        pairs
            .iter()
            .map(|(value, label)| (value.to_string(), label.to_string()))
            .collect(),
    )
}

/// The default of the `date` field: `default=fields.Datetime.now`
/// (mail_message.py:177).
fn datetime_now_default() -> odoo_orm::fields::DefaultFn {
    Arc::new(|_recs: &Records| {
        Box::pin(async { Ok::<Value, OdooError>(Value::Datetime(odoo_orm::fields_temporal::datetime_now())) })
            as odoo_orm::fields::BoxedFieldFuture<'_, Value>
    })
}

/// `class MailMessage(models.Model)` (mail_message.py:100): message model
/// (from notifications to user input) — the class docstring is the
/// state-management / error-codes summary of the Python source.
pub struct MailMessage;

impl ModelDef for MailMessage {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'mail.message'`, `_inherit = ["bus.listener.mixin"]`,
        // `_description = 'Message'`, `_order = 'id desc'`,
        // `_rec_name = 'subject'` (mail_message.py:152-156). The class
        // attributes `_access_domain_heavy = True` has no ModelMeta
        // equivalent (see the file header).
        let meta = ModelMeta {
            inherit: vec!["bus.listener.mixin".into()],
            ..ModelMeta::new("mail.message")
                .description("Message")
                .order("id desc")
                .rec_name("subject")
        };
        // `_model_res_id_idx = models.Index("(model, res_id)")`,
        // `_model_res_id_id_idx = models.Index("(model, res_id, id)")`
        // (mail_message.py:322-323) — the SQL object name is the class
        // attribute without its leading underscore (`__set_name__`).
        meta.index(TableObject::index("model_res_id_idx", "(model, res_id)"))
            .index(TableObject::index("model_res_id_id_idx", "(model, res_id, id)"))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // content (mail_message.py:175-188)
            FieldDef::char("subject").string("Subject"), // allow_sudo_search unset
            FieldDef::datetime("date")
                .string("Date")
                .default(datetime_now_default()) // default=fields.Datetime.now
                .allow_sudo_search(),
            FieldDef::html("body")
                .string("Contents")
                .default(v!(""))
                .html_option("sanitize_style", true),
            FieldDef::char("preview")
                .string("Preview")
                .compute("_compute_preview")
                .help("The text-only beginning of the body used as email preview."),
            FieldDef::many2many("linked_message_ids", "mail.message", "", "", "")
                .compute("_compute_linked_message_ids"), // computed: no relation table
            FieldDef::one2many("message_link_preview_ids", "mail.message.link.preview", "message_id")
                .groups("base.group_erp_manager"),
            FieldDef::one2many("reaction_ids", "mail.message.reaction", "message_id")
                .string("Reactions")
                .groups("base.group_system"),
            // Attachments are linked to a document through model / res_id and
            // to the message through this field. (mail_message.py:189)
            FieldDef::many2many("attachment_ids", "ir.attachment", "message_attachment_rel", "message_id", "attachment_id")
                .string("Attachments")
                .bypass_search_access(true),
            FieldDef::many2one("parent_id", "mail.message")
                .string("Parent Message")
                .index(IndexSpec::BTreeNotNull)
                .ondelete("set null")
                .allow_sudo_search(),
            FieldDef::one2many("child_ids", "mail.message", "parent_id")
                .string("Child Messages")
                .allow_sudo_search(),
            // related document (mail_message.py:197-226)
            FieldDef::char("model").string("Related Document Model").allow_sudo_search(),
            FieldDef::many2one_reference("res_id")
                .string("Related Document ID")
                .model_field("model")
                .allow_sudo_search(),
            // `compute=lambda self: self._compute_res_access('read')` — the
            // lambda binds the operation, so each field carries a per-field
            // named method (see computes.rs, the port's field search/compute
            // machinery resolves the spec by name).
            FieldDef::boolean("res_access_read")
                .groups(NO_ACCESS)
                .compute("_compute_res_access_read")
                .search("_search_res_access_read")
                .compute_sudo(true)
                .depends_context(&["uid"]),
            FieldDef::boolean("res_access_write")
                .groups(NO_ACCESS)
                .compute("_compute_res_access_write")
                .search("_search_res_access_write")
                .compute_sudo(true)
                .depends_context(&["uid"]),
            FieldDef::boolean("res_access_create")
                .groups(NO_ACCESS)
                .compute("_compute_res_access_create")
                .search("_search_res_access_create")
                .compute_sudo(true)
                .depends_context(&["uid"]),
            FieldDef::boolean("res_access_unlink")
                .groups(NO_ACCESS)
                .compute("_compute_res_access_unlink")
                .search("_search_res_access_unlink")
                .compute_sudo(true)
                .depends_context(&["uid"]),
            FieldDef::char("record_name")
                .string("Message Record Name")
                .compute("_compute_record_name")
                .store(false),
            FieldDef::many2one("record_alias_domain_id", "mail.alias.domain")
                .string("Alias Domain")
                .ondelete("set null"),
            FieldDef::many2one("record_company_id", "res.company")
                .string("Company")
                .ondelete("set null")
                .allow_sudo_search(),
            // characteristics (mail_message.py:227-253)
            FieldDef::selection(
                "message_type",
                selection(&[
                    ("email", "Incoming Email"),
                    ("comment", "Comment"),
                    ("email_outgoing", "Outgoing Email"),
                    ("notification", "System notification"),
                    // somehow generated by system but with specific meaning / computation
                    ("auto_comment", "Automated Targeted Notification"),
                    ("out_of_office", "Out-of-office Message"),
                    ("user_notification", "User Specific Notification"),
                    ("tracking", "Tracking"),
                ]),
            )
            .string("Type")
            .required(true)
            .default(v!("comment"))
            .allow_sudo_search()
            .help(
                "Used to categorize message generator\n\
                 'email': generated by an incoming email e.g. mailgateway\n\
                 'comment': generated by user input e.g. through discuss or composer\n\
                 'email_outgoing': generated by a mailing\n\
                 'notification': generated by system e.g. tracking messages\n\
                 'auto_comment': generated by automated notification mechanism e.g. acknowledgment\n\
                 'user_notification': generated for a specific recipient",
            ),
            FieldDef::many2one("subtype_id", "mail.message.subtype")
                .string("Subtype")
                .ondelete("set null")
                .index(true)
                .allow_sudo_search(),
            FieldDef::many2one("mail_activity_type_id", "mail.activity.type")
                .string("Mail Activity Type")
                .index(IndexSpec::BTreeNotNull)
                .ondelete("set null")
                .allow_sudo_search(),
            FieldDef::boolean("is_internal")
                .string("Employee Only")
                .help("Hide to public / portal users, independently from subtype configuration."),
            // origin (mail_message.py:254-261)
            FieldDef::char("email_from").string("From").allow_sudo_search().help(
                "Email address of the sender. This field is set when no matching partner is found and replaces the author_id field in the chatter.",
            ),
            FieldDef::many2one("author_id", "res.partner")
                .string("Author")
                .index(true)
                .ondelete("set null")
                .allow_sudo_search()
                .help("Author of the message. If not set, email_from may hold an email address that did not match any partner."),
            FieldDef::binary("author_avatar")
                .string("Author's avatar")
                .related("author_id.avatar_128")
                .depends(&["author_id"])
                .readonly(false),
            FieldDef::many2one("author_guest_id", "mail.guest").string("Guest"),
            FieldDef::boolean("is_current_user_or_guest_author").compute("_compute_is_current_user_or_guest_author"),
            // recipients: include inactive partners (they may have been archived after
            // the message was sent, but they should remain visible in the relation)
            // (mail_message.py:262-270)
            FieldDef::many2many("partner_ids", "res.partner", "", "", "")
                .string("Recipients (To)")
                .context(vals! {"active_test": false}) // implicit relation: mail_message_res_partner_rel
                .allow_sudo_search(),
            FieldDef::many2many("partner_cc_ids", "res.partner", "mail_message_res_partner_cc_rel", "", "")
                .string("Recipients (Cc)")
                .context(vals! {"active_test": false})
                .allow_sudo_search(),
            // email recipients of incoming emails: comma separated list of emails (not necessarily normalized)
            FieldDef::text("incoming_email_to").string("Emails To"),
            FieldDef::char("incoming_email_cc").string("Emails Cc"),
            // email recipients of outgoing emails: comma separated list of emails (not necessarily normalized)
            FieldDef::char("outgoing_email_to").string("emails To"),
            // list of partner having a notification. Caution: list may change over time because of notif gc cron.
            // mainly usefull for testing (mail_message.py:272-280)
            FieldDef::many2many("notified_partner_ids", "res.partner", "mail_notification", "", "")
                .string("Partners with Need Action")
                .context(vals! {"active_test": false})
                .depends(&["notification_ids"])
                .copy(false),
            FieldDef::boolean("needaction")
                .string("Need Action")
                .compute("_compute_needaction")
                .search("_search_needaction")
                .allow_sudo_search(),
            FieldDef::boolean("has_error")
                .string("Has error")
                .compute("_compute_has_error")
                .search("_search_has_error")
                .allow_sudo_search(),
            // notifications (mail_message.py:281-285)
            FieldDef::one2many("notification_ids", "mail.notification", "mail_message_id")
                .string("Notifications")
                .bypass_search_access(true)
                .copy(false)
                .depends(&["notified_partner_ids"])
                .allow_sudo_search(),
            // user interface (mail_message.py:286-298)
            FieldDef::many2many("bookmarked_partner_ids", "res.partner", "mail_message_res_partner_bookmarked_rel", "", "")
                .string("Bookmarked By")
                .allow_sudo_search(),
            FieldDef::datetime("pinned_at").string("Pinned").help("Datetime at which the message has been pinned"),
            FieldDef::boolean("is_bookmarked")
                .string("Bookmarked")
                .compute("_compute_is_bookmarked")
                .search("_search_is_bookmarked")
                .allow_sudo_search()
                .help("Current user has bookmarked this message"),
            // polls (mail_message.py:299-302)
            FieldDef::one2many("ended_poll_ids", "mail.poll", "end_message_id"),
            FieldDef::one2many("started_poll_ids", "mail.poll", "start_message_id"),
            FieldDef::boolean("has_poll").compute("_compute_has_poll").compute_sudo(true),
            // mail gateway (mail_message.py:303-309)
            FieldDef::boolean("reply_to_force_new").string("No threading for answers").help(
                "If true, answers do not go in the original document discussion thread. Instead, it will check for the reply_to in tracking message-id and redirected accordingly. This has an impact on the generated message-id.",
            ),
            FieldDef::char("message_id")
                .string("Message-Id")
                .help("Message unique identifier")
                .index(IndexSpec::BTree)
                .readonly(true)
                .copy(false),
            FieldDef::char("reply_to")
                .string("Reply-To")
                .allow_sudo_search()
                .help("Reply email address. Setting the reply_to bypasses the automatic thread creation."),
            FieldDef::many2one("mail_server_id", "ir.mail_server").string("Outgoing mail server"),
            // send notification information (for resend / reschedule) (mail_message.py:310-312)
            FieldDef::char("email_layout_xmlid").string("Layout").copy(false), // xml id of layout
            FieldDef::boolean("email_add_signature").default(v!(true)),
            // `mail.mail` inherits from `mail.message`: by setting up the
            // inverse one2many, the search for the mails linked to the
            // `mail.message` is avoided (mail_message.py:313-320)
            FieldDef::one2many("mail_ids", "mail.mail", "mail_message_id").string("Mails").groups("base.group_system"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // `@api.model def default_get(self, fields)` (mail_message.py:163)
            Method::new("default_get", computes::default_get),
            // `@api.depends('body') def _compute_preview` (mail_message.py:326)
            Method::new("_compute_preview", computes::_compute_preview).depends(&["body"]),
            // `@api.depends_context("uid") @api.depends("body")
            //  def _compute_linked_message_ids` (mail_message.py:336)
            Method::new("_compute_linked_message_ids", computes::_compute_linked_message_ids)
                .depends_context(&["uid"])
                .depends(&["body"]),
            // `@api.depends('model', 'res_id') def _compute_record_name` (mail_message.py:362)
            Method::new("_compute_record_name", computes::_compute_record_name).depends(&["model", "res_id"]),
            // `@api.depends('author_id', 'author_guest_id')
            //  @api.depends_context('guest', 'uid')
            //  def _compute_is_current_user_or_guest_author` (mail_message.py:374)
            Method::new("_compute_is_current_user_or_guest_author", computes::_compute_is_current_user_or_guest_author)
                .depends(&["author_id", "author_guest_id"])
                .depends_context(&["guest", "uid"]),
            // `def _compute_needaction` (mail_message.py:385)
            Method::new("_compute_needaction", computes::_compute_needaction),
            // `@api.model def _search_needaction(self, operator, operand)` (mail_message.py:395)
            Method::new("_search_needaction", computes::_search_needaction).model(),
            // `def _compute_has_error` (mail_message.py:402)
            Method::new("_compute_has_error", computes::_compute_has_error),
            // `def _search_has_error(self, operator, operand)` (mail_message.py:409)
            Method::new("_search_has_error", computes::_search_has_error),
            // `@api.depends("bookmarked_partner_ids") @api.depends_context("uid")
            //  def _compute_is_bookmarked` (mail_message.py:416)
            Method::new("_compute_is_bookmarked", computes::_compute_is_bookmarked)
                .depends(&["bookmarked_partner_ids"])
                .depends_context(&["uid"]),
            // `@api.model def _search_is_bookmarked(self, operator, operand)` (mail_message.py:429)
            Method::new("_search_is_bookmarked", computes::_search_is_bookmarked).model(),
            // `@api.depends('started_poll_ids', 'ended_poll_ids')
            //  def _compute_has_poll` (mail_message.py:435)
            Method::new("_compute_has_poll", computes::_compute_has_poll).depends(&["started_poll_ids", "ended_poll_ids"]),
            // `@api.model def _search(...)` (mail_message.py:443)
            Method::new("_search", search::_search).model(),
            // `def _compute_res_access(self, operation)` (mail_message.py:485)
            Method::new("_compute_res_access", computes::_compute_res_access),
            // `def _search_res_access(self, operation, domain_operator)` (mail_message.py:499)
            Method::new("_search_res_access", computes::_search_res_access),
            // the `compute=`/`search=` lambdas of the four `res_access_*`
            // fields (mail_message.py:200-223), which bind the operation
            Method::new("_compute_res_access_read", computes::_compute_res_access_read),
            Method::new("_compute_res_access_write", computes::_compute_res_access_write),
            Method::new("_compute_res_access_create", computes::_compute_res_access_create),
            Method::new("_compute_res_access_unlink", computes::_compute_res_access_unlink),
            Method::new("_search_res_access_read", computes::_search_res_access_read),
            Method::new("_search_res_access_write", computes::_search_res_access_write),
            Method::new("_search_res_access_create", computes::_search_res_access_create),
            Method::new("_search_res_access_unlink", computes::_search_res_access_unlink),
            // `def _get_search_domain_share(self)` (mail_message.py:579)
            Method::new("_get_search_domain_share", computes::_get_search_domain_share),
            // `def _filter_accessible_from_query(self, query, operation)` (mail_message.py:584)
            Method::new("_filter_accessible_from_query", search::_filter_accessible_from_query),
            // `def _make_access_error_message(self, operation, domain)` (mail_message.py:759)
            Method::new("_make_access_error_message", search::_make_access_error_message),
            // `def _get_with_access(self, mode="read", **kwargs)` (mail_message.py:773)
            Method::new("_get_with_access", search::_get_with_access),
            // `@api.model_create_multi def create(self, vals_list)` (mail_message.py:797)
            Method::new("create", crud::create).create_multi(),
            // `def write(self, vals)` (mail_message.py:886)
            Method::new("write", crud::write),
            // `def unlink(self)` (mail_message.py:902)
            Method::new("unlink", crud::unlink),
            // `def export_data(self, fields_to_export)` (mail_message.py:925)
            Method::new("export_data", crud::export_data),
            // `def action_open_document(self)` (mail_message.py:935)
            Method::new("action_open_document", crud::action_open_document),
            // `@api.model def mark_all_as_read(self, domain=None)` (mail_message.py:951)
            Method::new("mark_all_as_read", discuss::mark_all_as_read).model(),
            // `def set_message_done(self)` (mail_message.py:975)
            Method::new("set_message_done", discuss::set_message_done),
            // `def mark_as_unread(self)` (mail_message.py:995)
            Method::new("mark_as_unread", discuss::mark_as_unread),
            // `@api.model def _message_fetch(...)` (mail_message.py:1012)
            Method::new("_message_fetch", discuss::_message_fetch).model(),
            // `def _get_tracking_values_domain(self, search_term)` (mail_message.py:1071)
            Method::new("_get_tracking_values_domain", discuss::_get_tracking_values_domain),
            // `def _message_reaction(self, content, action, partner, guest, store=None)` (mail_message.py:1104)
            Method::new("_message_reaction", discuss::_message_reaction),
            // `def _bus_send_reaction_group(self, content)` (mail_message.py:1134)
            Method::new("_bus_send_reaction_group", discuss::_bus_send_reaction_group),
            // `def _store_reaction_group_fields(self, res, *, content=None)` (mail_message.py:1138)
            Method::new("_store_reaction_group_fields", store::_store_reaction_group_fields),
            // `def _store_message_fields(self, res, *, ...)` (mail_message.py:1208)
            Method::new("_store_message_fields", store::_store_message_fields),
            // `def _store_message_link_previews_fields(self, res)` (mail_message.py:1418)
            Method::new("_store_message_link_previews_fields", store::_store_message_link_previews_fields),
            // `def _store_author_dynamic_fields(self, res)` (mail_message.py:1431)
            Method::new("_store_author_dynamic_fields", store::_store_author_dynamic_fields),
            // `def _store_partner_name_dynamic_fields(self, res)` (mail_message.py:1434)
            Method::new("_store_partner_name_dynamic_fields", store::_store_partner_name_dynamic_fields),
            // `def _store_attachment_dynamic_fields(self, attachment_res)` (mail_message.py:1437)
            Method::new("_store_attachment_dynamic_fields", store::_store_attachment_dynamic_fields),
            // `def _store_linked_messages_fields(self, res)` (mail_message.py:1441)
            Method::new("_store_linked_messages_fields", store::_store_linked_messages_fields),
            // `def _store_extra_fields(self, res, *, format_reply)` (mail_message.py:1457)
            Method::new("_store_extra_fields", store::_store_extra_fields),
            // `def _store_notification_fields(self, res)` (mail_message.py:1460)
            Method::new("_store_notification_fields", store::_store_notification_fields),
            // `def _notify_message_notification_update(self)` (mail_message.py:1475)
            Method::new("_notify_message_notification_update", store::_notify_message_notification_update),
            // `def _bus_channels(self)` (mail_message.py:1505)
            Method::new("_bus_channels", store::_bus_channels),
            // `def _filter_empty(self)` (mail_message.py:1512)
            Method::new("_filter_empty", tools::_filter_empty),
            // `def _get_empty_domain(self)` (mail_message.py:1518)
            Method::new("_get_empty_domain", tools::_get_empty_domain),
            // `@api.model def _get_reply_to(self, values)` (mail_message.py:1532)
            Method::new("_get_reply_to", tools::_get_reply_to).model(),
            // `@api.model def _get_message_id(self, values)` (mail_message.py:1546)
            Method::new("_get_message_id", tools::_get_message_id).model(),
            // `def _is_thread_message(self, thread=None)` (mail_message.py:1557)
            Method::new("_is_thread_message", tools::_is_thread_message),
            // `def _invalidate_documents(self, model=None, res_id=None)` (mail_message.py:1564)
            Method::new("_invalidate_documents", tools::_invalidate_documents),
            // `def _records_by_model_name(self)` (mail_message.py:1580)
            Method::new("_records_by_model_name", tools::_records_by_model_name),
            // `def _record_by_message(self)` (mail_message.py:1594)
            Method::new("_record_by_message", tools::_record_by_message),
        ]
    }
}

/// The model classes of this unit, in the order of the Python file, for
/// `models::all()`: `mail.message`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailMessage)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use odoo_orm::fields::MethodSpec;

    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let message = MailMessage;
        assert_eq!(message.module(), "mail");
        let meta = message.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.message"));
        // `_inherit = ["bus.listener.mixin"]`
        assert_eq!(meta.inherit.as_slice(), &["bus.listener.mixin".to_string()]);
        assert_eq!(meta.description.as_deref(), Some("Message"));
        assert_eq!(meta.order.as_deref(), Some("id desc"));
        assert_eq!(meta.rec_name.as_deref(), Some("subject"));
        // `_model_res_id_idx` / `_model_res_id_id_idx` (mail_message.py:322)
        let indexes: Vec<String> = meta.indexes.iter().map(|index| index.name.clone()).collect();
        assert_eq!(indexes, vec!["model_res_id_idx".to_string(), "model_res_id_id_idx".to_string()]);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailMessage.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "subject", "date", "body", "preview", "linked_message_ids", "message_link_preview_ids",
                "reaction_ids", "attachment_ids", "parent_id", "child_ids", "model", "res_id",
                "res_access_read", "res_access_write", "res_access_create", "res_access_unlink",
                "record_name", "record_alias_domain_id", "record_company_id", "message_type", "subtype_id",
                "mail_activity_type_id", "is_internal", "email_from", "author_id", "author_avatar",
                "author_guest_id", "is_current_user_or_guest_author", "partner_ids", "partner_cc_ids",
                "incoming_email_to", "incoming_email_cc", "outgoing_email_to", "notified_partner_ids",
                "needaction", "has_error", "notification_ids", "bookmarked_partner_ids", "pinned_at",
                "is_bookmarked", "ended_poll_ids", "started_poll_ids", "has_poll", "reply_to_force_new",
                "message_id", "reply_to", "mail_server_id", "email_layout_xmlid", "email_add_signature",
                "mail_ids",
            ]
        );
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // `date = fields.Datetime('Date', default=fields.Datetime.now, allow_sudo_search=True)`
        assert!(field_of("date").default.is_some());
        // `body = fields.Html('Contents', default='', sanitize_style=True)`
        assert!(matches!(&field_of("body").default, Some(MethodSpec::Static(value)) if value.py_eq(&v!(""))));
        // `attachment_ids = fields.Many2many('ir.attachment', 'message_attachment_rel',
        //  'message_id', 'attachment_id', ..., bypass_search_access=True)`
        let attachment_ids = field_of("attachment_ids");
        assert_eq!(attachment_ids.comodel(), Some("ir.attachment"));
        let odoo_orm::fields::FieldArgs::Many2many { relation, column1, column2, .. } = &attachment_ids.args else {
            panic!("attachment_ids is a many2many");
        };
        assert_eq!(relation.as_deref(), Some("message_attachment_rel"));
        assert_eq!(column1.as_deref(), Some("message_id"));
        assert_eq!(column2.as_deref(), Some("attachment_id"));
        assert!(odoo_orm::fields_relational::bypass_search_access(attachment_ids));
        // `parent_id` index and ondelete
        let parent_id = field_of("parent_id");
        assert_eq!(parent_id.index, Some(IndexSpec::BTreeNotNull));
        let odoo_orm::fields::FieldArgs::Many2one { ondelete, .. } = &parent_id.args else {
            panic!("parent_id is a many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("set null"));
        // `res_id = fields.Many2oneReference('Related Document ID', model_field='model')`
        let res_id = field_of("res_id");
        assert_eq!(res_id.ty, odoo_orm::fields::FieldType::Many2oneReference);
        let odoo_orm::fields::FieldArgs::Many2oneReference { model_field } = &res_id.args else {
            panic!("res_id is a many2one_reference");
        };
        assert_eq!(model_field.as_deref(), Some("model"));
        // the four `res_access_*` fields: NO_ACCESS groups, lambda-bound
        // compute/search, compute_sudo and depends_context
        for name in ["res_access_read", "res_access_write", "res_access_create", "res_access_unlink"] {
            let field = field_of(name);
            assert!(
                matches!(&field.groups, Some(odoo_orm::fields::GroupsSpec::XmlIds(xmlids)) if xmlids == NO_ACCESS),
                "{name}"
            );
            assert_eq!(
                field.compute.as_ref().and_then(MethodSpec::as_name),
                Some(match name {
                    "res_access_read" => "_compute_res_access_read",
                    "res_access_write" => "_compute_res_access_write",
                    "res_access_create" => "_compute_res_access_create",
                    _ => "_compute_res_access_unlink",
                }),
                "{name}"
            );
            assert_eq!(field.compute_sudo, Some(true), "{name}");
            assert_eq!(
                field.depends_context.clone().unwrap_or_default(),
                vec!["uid".to_string()],
                "{name}"
            );
        }
        // `record_name = fields.Char(..., compute='_compute_record_name', store=False)`
        let record_name = field_of("record_name");
        assert_eq!(record_name.store, Some(false));
        // `message_type` selection values
        let message_type = field_of("message_type");
        assert_eq!(message_type.required, Some(true));
        assert!(matches!(&message_type.default, Some(MethodSpec::Static(value)) if value.py_eq(&v!("comment"))));
        // `partner_cc_ids` explicit relation
        let partner_cc_ids = field_of("partner_cc_ids");
        let odoo_orm::fields::FieldArgs::Many2many { relation, .. } = &partner_cc_ids.args else {
            panic!("partner_cc_ids is a many2many");
        };
        assert_eq!(relation.as_deref(), Some("mail_message_res_partner_cc_rel"));
        // `message_id` index / readonly / copy
        let message_id = field_of("message_id");
        assert_eq!(message_id.index, Some(IndexSpec::BTree));
        assert_eq!(message_id.readonly, Some(true));
        assert_eq!(message_id.copy, Some(false));
        // `mail_ids` groups
        assert!(matches!(
            field_of("mail_ids").groups,
            Some(odoo_orm::fields::GroupsSpec::XmlIds(ref xmlids)) if xmlids.as_str() == "base.group_system"
        ));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailMessage.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "default_get",
                "_compute_preview",
                "_compute_linked_message_ids",
                "_compute_record_name",
                "_compute_is_current_user_or_guest_author",
                "_compute_needaction",
                "_search_needaction",
                "_compute_has_error",
                "_search_has_error",
                "_compute_is_bookmarked",
                "_search_is_bookmarked",
                "_compute_has_poll",
                "_search",
                "_compute_res_access",
                "_search_res_access",
                "_compute_res_access_read",
                "_compute_res_access_write",
                "_compute_res_access_create",
                "_compute_res_access_unlink",
                "_search_res_access_read",
                "_search_res_access_write",
                "_search_res_access_create",
                "_search_res_access_unlink",
                "_get_search_domain_share",
                "_filter_accessible_from_query",
                "_make_access_error_message",
                "_get_with_access",
                "create",
                "write",
                "unlink",
                "export_data",
                "action_open_document",
                "mark_all_as_read",
                "set_message_done",
                "mark_as_unread",
                "_message_fetch",
                "_get_tracking_values_domain",
                "_message_reaction",
                "_bus_send_reaction_group",
                "_store_reaction_group_fields",
                "_store_message_fields",
                "_store_message_link_previews_fields",
                "_store_author_dynamic_fields",
                "_store_partner_name_dynamic_fields",
                "_store_attachment_dynamic_fields",
                "_store_linked_messages_fields",
                "_store_extra_fields",
                "_store_notification_fields",
                "_notify_message_notification_update",
                "_bus_channels",
                "_filter_empty",
                "_get_empty_domain",
                "_get_reply_to",
                "_get_message_id",
                "_is_thread_message",
                "_invalidate_documents",
                "_records_by_model_name",
                "_record_by_message",
            ]
        );
        let flags_of = |name: &str| {
            methods
                .iter()
                .find(|m| m.name == name)
                .map(|m| m.flags.clone())
                .unwrap()
        };
        // `@api.model`
        for name in [
            "_search_needaction",
            "_search_is_bookmarked",
            "_search",
            "mark_all_as_read",
            "_message_fetch",
            "_get_reply_to",
            "_get_message_id",
        ] {
            assert!(flags_of(name).model, "{name}");
        }
        // `@api.model_create_multi`
        assert!(flags_of("create").create_multi);
        // the decorators of the computes
        assert_eq!(flags_of("_compute_preview").depends, vec!["body"]);
        let linked = flags_of("_compute_linked_message_ids");
        assert_eq!(linked.depends_context, vec!["uid"]);
        assert_eq!(linked.depends, vec!["body"]);
        assert_eq!(flags_of("_compute_record_name").depends, vec!["model", "res_id"]);
        assert_eq!(
            flags_of("_compute_is_current_user_or_guest_author").depends,
            vec!["author_id", "author_guest_id"]
        );
        assert_eq!(
            flags_of("_compute_is_current_user_or_guest_author").depends_context,
            vec!["guest", "uid"]
        );
        assert_eq!(
            flags_of("_compute_is_bookmarked").depends,
            vec!["bookmarked_partner_ids"]
        );
        assert_eq!(flags_of("_compute_is_bookmarked").depends_context, vec!["uid"]);
        assert_eq!(
            flags_of("_compute_has_poll").depends,
            vec!["started_poll_ids", "ended_poll_ids"]
        );
    }

    #[test]
    fn test_defs_is_the_mail_message_class() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().name.as_deref(), Some("mail.message"));
    }

    #[test]
    fn test_allow_sudo_search_flags_match_the_python_fields() {
        // the fields Python declares with allow_sudo_search=True
        // (mail_message.py:177-308)
        let fields = MailMessage.fields();
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        for name in [
            "date",
            "parent_id",
            "child_ids",
            "model",
            "res_id",
            "record_company_id",
            "message_type",
            "subtype_id",
            "mail_activity_type_id",
            "email_from",
            "author_id",
            "partner_ids",
            "partner_cc_ids",
            "needaction",
            "has_error",
            "notification_ids",
            "bookmarked_partner_ids",
            "is_bookmarked",
            "reply_to",
        ] {
            assert!(field_of(name).allow_sudo_search, "{name}");
        }
        // the neighbouring fields without the flag
        for name in [
            "subject", "body", "preview", "record_name", "author_avatar", "author_guest_id",
            "notified_partner_ids", "incoming_email_cc", "pinned_at", "mail_server_id",
            "email_layout_xmlid",
        ] {
            assert!(!field_of(name).allow_sudo_search, "{name}");
        }
    }

    #[test]
    fn test_allow_sudo_search_reads_the_field_flag() {
        // the transcribed `ir_attachment.allow_sudo_search`: per comma part,
        // the leading dotted path, the magic columns skipped, a KeyError on an
        // unknown field
        let mut class = odoo_orm::model_class::ModelClass::new(
            "mail.message",
            odoo_orm::model_class::ModelMeta::new("mail.message"),
        );
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        let flagged = odoo_orm::fields::FieldDef::char("model").allow_sudo_search();
        class.fields.insert("model".to_string(), flagged);
        class.fields.insert("plain".to_string(), odoo_orm::fields::FieldDef::char("plain"));
        let author = odoo_orm::fields::FieldDef::many2one("author_id", "res.partner").allow_sudo_search();
        class.fields.insert("author_id".to_string(), author);
        let plain_author = odoo_orm::fields::FieldDef::many2one("other_id", "res.partner");
        class.fields.insert("other_id".to_string(), plain_author);
        // empty / blank: everything allowed
        assert!(allow_sudo_search(&class, "").unwrap());
        // a flagged field, a dotted path through it, a magic column
        assert!(allow_sudo_search(&class, "model").unwrap());
        assert!(allow_sudo_search(&class, "author_id.name").unwrap());
        assert!(allow_sudo_search(&class, "id").unwrap());
        assert!(allow_sudo_search(&class, "create_date, model desc").unwrap());
        // an unflagged field, directly or through the dotted path
        assert!(!allow_sudo_search(&class, "plain").unwrap());
        assert!(!allow_sudo_search(&class, "other_id.name").unwrap());
        // mixed parts: the first unflagged part decides
        assert!(!allow_sudo_search(&class, "model desc, plain").unwrap());
        // an unknown field: the Python KeyError
        let err = allow_sudo_search(&class, "nope").unwrap_err();
        assert!(err.to_string().contains("KeyError"), "{err}");
    }

    #[test]
    fn test_condition_field_exprs_walks_in_map_conditions_order() {
        use odoo_orm::domains::{CondValue, Domain};
        // the legacy leaves and the conditions are the same pre-order walk:
        // the k-th expression is the k-th condition `map_conditions` visits
        let domain = Domain::condition("model", "=", CondValue::from_value("x"))
            .and_(Domain::condition("res_id", "in", CondValue::from_value(v!([1, 2]))))
            .and_(Domain::condition("author_id.name", "ilike", CondValue::from_value("abc")))
            .or_(Domain::condition("is_internal", "=", CondValue::from_value(false)));
        assert_eq!(
            condition_field_exprs(&domain),
            vec!["model", "res_id", "author_id.name", "is_internal"]
        );
        // a single condition, and a negation
        let single = Domain::condition("model", "=", CondValue::from_value("x"));
        assert_eq!(condition_field_exprs(&single), vec!["model"]);
        assert_eq!(condition_field_exprs(&single.not()), vec!["model"]);
    }

    #[tokio::test]
    async fn test_condition_values_extracts_the_in_values() {
        // the transcribed `ir_attachment.condition_values`: the values of the
        // first `in` condition on the field after optimization
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "mail.message",
            odoo_orm::model_class::ModelMeta::new("mail.message"),
        );
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        class.fields.insert("model".to_string(), odoo_orm::fields::FieldDef::char("model"));
        class.fields.insert("plain".to_string(), odoo_orm::fields::FieldDef::char("plain"));
        class.fields
            .insert("res_id".to_string(), odoo_orm::fields::FieldDef::many2one_reference("res_id"));
        registry.models.insert("mail.message".to_string(), Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = env.model("mail.message");
        use odoo_orm::domains::{CondValue, Domain};
        let domain = Domain::condition("model", "in", CondValue::from_value(v!(["a", "b"])))
            .and_(Domain::condition("plain", "=", CondValue::from_value("x")))
            .and_(Domain::condition("res_id", "=", CondValue::from_value(7)));
        let values = condition_values(&recs, "model", &domain).await.unwrap();
        assert_eq!(values, Some(v!(["a", "b"])));
        // the optimizer normalizes `=` into `in` (Python's condition step does
        // the same), so `plain = 'x'` gives its value too
        let values = condition_values(&recs, "plain", &domain).await.unwrap();
        assert_eq!(values, Some(v!(["x"])));
        // `res_id = 7` optimizes into `res_id in {7}`, which the helper extracts
        let values = condition_values(&recs, "res_id", &domain).await.unwrap();
        assert_eq!(values, Some(v!([7])));
        // a field with no condition in the domain: None
        let values = condition_values(&recs, "author_id", &domain).await.unwrap();
        assert_eq!(values, None);
        // the whole domain kept: the optimizer merges the or'd in-conditions of
        // the same field into one, whose value the helper returns
        let or_domain = Domain::condition("model", "in", CondValue::from_value(v!(["x"])))
            .or_(Domain::condition("model", "in", CondValue::from_value(v!(["y"]))));
        let values = condition_values(&recs, "model", &or_domain).await.unwrap();
        assert_eq!(values, Some(v!(["x", "y"])));
    }

    #[test]
    fn test_records_ids_eq_compares_ids_as_a_set() {
        // the helper stands for Python `recordset == other`: same model and
        // same ids as a set, any environment (contract §6 deviation)
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "mail.message",
            odoo_orm::model_class::ModelMeta::new("mail.message"),
        );
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        registry.models.insert("mail.message".to_string(), Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let a = env.model("mail.message").browse(vec![Id::Db(1), Id::Db(2)]);
        let b = env.model("mail.message").browse(vec![Id::Db(2), Id::Db(1)]);
        let c = env.model("mail.message").browse(vec![Id::Db(1)]);
        // same ids in another order compare equal (Python set comparison)…
        assert!(records_ids_eq(&a, &b));
        // …although the port's PartialEq keeps the order and the env
        assert_ne!(a, b);
        assert!(!records_ids_eq(&a, &c));
    }

    #[test]
    fn test_html_escape_no_quotes() {
        // `html.escape(search_term, quote=False)`: & < > only
        assert_eq!(html_escape_no_quotes("a<b>&c\"d"), "a&lt;b&gt;&amp;c\"d");
    }

    #[test]
    fn test_ids_of_value_shapes() {
        // the shapes the dynamic calls carry: one id, a list of ids, falsy
        assert_eq!(ids_of_value(&Value::Int(3)), vec![Id::Db(3)]);
        assert_eq!(
            ids_of_value(&Value::from_vec([Value::Int(1), Value::Int(2)])),
            vec![Id::Db(1), Id::Db(2)]
        );
        assert!(ids_of_value(&Value::Bool(false)).is_empty());
        assert!(ids_of_value(&null).is_empty());
    }

    #[tokio::test]
    async fn test_rec_ids_value_of() {
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "mail.message",
            odoo_orm::model_class::ModelMeta::new("mail.message"),
        );
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        registry.models.insert("mail.message".to_string(), Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = env.model("mail.message").browse(vec![Id::Db(7)]);
        assert_eq!(rec_ids_value(&recs).unwrap(), Value::from_vec([Value::Int(7)]));
        // an empty recordset gives `False`, like Python's falsy recordset
        let empty = env.model("mail.message");
        assert_eq!(rec_ids_value(&empty).unwrap(), Value::Bool(false));
    }
}
