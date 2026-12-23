//! Port of `odoo/addons/mail/models/mail_template.py` (unit
//! mail-mdl-mail_template): `MailTemplate` (`mail.template`), the templates
//! for sending email.
//!
//! The method bodies live in the submodules next to this file: `computes`
//! (the defaults, the model-domain helper, the compute and search methods and
//! the onchange), `crud` (the ownership fix, the render checks and the CRUD
//! overrides / actions) and `generate` (the value generation used to build
//! mails from a template) and `send` (the `send_mail` entry points and the
//! email-values sanitation).
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod mail_template`, which makes implicit
//! submodule resolution look next to the including file instead of next to
//! this one. With the explicit paths both the unit crate and the real crate
//! (`src/models.rs` doing a plain `pub mod mail_template;`) resolve the same
//! files.

#[path = "mail_template/computes.rs"]
pub mod computes;
#[path = "mail_template/crud.rs"]
pub mod crud;
#[path = "mail_template/generate.rs"]
pub mod generate;
#[path = "mail_template/send.rs"]
pub mod send;

#[cfg(test)]
#[path = "mail_template/tests.rs"]
mod tests;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `_logger = logging.getLogger(__name__)` (mail_template.py:12): the logger
/// name of the Python module (the port logs through the `log` crate).
pub const LOGGER_NAME: &str = "odoo.addons.mail.models.mail_template";

// ---------------------------------------------------------------------------
// Helpers shared by the submodules: the dynamic-call plumbing (a recordset
// travels through a dynamic call as ids, contract §13) and the render-results
// shape (a `{res_id: values}` dict reads as an `Object` keyed by the decimal
// string of the id — a JSON object cannot carry int keys).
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

/// The dict a dynamic call returned.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method returns through a dynamic call (`Domain.iter_legacy()`).
pub(crate) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `hasattr(recordset, method)`: the class knows the method
/// (the same probe as the mail_thread_2 unit's `has_method`; a unit crate
/// cannot see another unit's file).
pub(crate) fn has_method(recs: &Records, method: &str) -> bool {
    recs.class().method_chain(method).is_some()
}

/// The key of a `res_id` in the render-results dicts (`str(res_id)`).
pub(crate) fn res_id_key(res_id: i64) -> String {
    res_id.to_string()
}

/// The `render_results` entry of a `res_id`, created empty when missing
/// (Python: `render_results.setdefault(res_id, {})`).
pub(crate) fn results_entry<'a>(render_results: &'a mut Object, res_id: i64) -> &'a mut Object {
    render_results
        .entry(res_id_key(res_id))
        .or_insert_with(|| Value::Object(Object::new()))
        .as_object_mut()
        .expect("render_results entries are dicts")
}

/// `hasattr(self.env[model], '_mail_template_default_values')`: whether the
/// composed class of ``model`` carries the mail-template default hook.
pub(crate) fn model_has_template_defaults(recs: &Records, model: &str) -> bool {
    recs.env().contains_model(model)
        && recs
            .env()
            .registry()
            .get(model)
            .is_some_and(|class| class.method_chain("_mail_template_default_values").is_some())
}

// ---------------------------------------------------------------------------
// `MailTemplate` (mail_template.py:15).
// ---------------------------------------------------------------------------

/// `class MailTemplate(models.Model)` (mail_template.py:15): Templates for
/// sending email. `_name = 'mail.template'`,
/// `_inherit = ['mail.render.mixin', 'template.reset.mixin']`.
pub struct MailTemplate;

impl MailTemplate {
    /// `_unrestricted_rendering = True` (mail_template.py:22): the template
    /// renders with the unrestricted (server-side) rendering rights. No
    /// `ModelMeta` slot yet — kept as an associated constant (status file).
    pub const UNRESTRICTED_RENDERING: bool = true;
}

impl ModelDef for MailTemplate {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name` kept with `_inherit` (the redefinition case of contract §4).
        ModelMeta {
            inherit: vec!["mail.render.mixin".into(), "template.reset.mixin".into()],
            ..ModelMeta::new("mail.template")        // _name
                .description("Email Template")       // _description
                .order("user_id, name, id")          // _order
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // description
            FieldDef::char("name").string("Name").translate(true),
            FieldDef::text("description")
                .string("Template Description")
                .translate(true)
                .help("This field is used for internal description of the template's usage."),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::selection(
                "template_category",
                SelectionSpec::Static(vec![
                    ("base_template".into(), "Base Template".into()),
                    ("hidden_template".into(), "Hidden Template".into()),
                    ("custom_template".into(), "Custom Template".into()),
                ]),
            )
            .compute("_compute_template_category")
            .search("_search_template_category"),
            FieldDef::many2one("model_id", "ir.model")
                .string("Applies to")
                .ondelete("cascade")
                // `domain=_get_non_abstract_models_domain` — the callable
                // domain form (`DomainSpec::Callable`).
                .domain(DomainSpec::Callable(Arc::new(computes::_get_non_abstract_models_domain))),
            FieldDef::char("model")
                .string("Related Document Model")
                .related("model_id.model")
                .index(true)
                .store(true)
                .readonly(true),
            FieldDef::char("subject")
                .string("Subject")
                .translate(true)
                .prefetch(true)
                .help("Subject (placeholders may be used here)"),
            FieldDef::char("email_from").string("Send From").help(
                "Sender address (placeholders may be used here). If not set, the default value will be the author's email alias if configured, or email address.",
            ),
            FieldDef::many2one("user_id", "res.users")
                .string("Owner")
                .domain(DomainSpec::from("[('share', '=', False)]")),
            // recipients
            FieldDef::boolean("use_default_to").string("Default Recipients").default(v!(true)).help(
                "Default recipients of the record:\n- partner (using id on a partner or the partner_id field) OR\n- email (using email_from or email field)",
            ),
            FieldDef::char("email_to")
                .string("To (Emails)")
                .help("Comma-separated recipient addresses (placeholders may be used here)"),
            FieldDef::char("partner_to")
                .string("To (Partners)")
                .help("Comma-separated ids of recipient To partners (placeholders may be used here)"),
            FieldDef::char("email_cc")
                .string("Cc")
                .help("Carbon copy recipients (placeholders may be used here)"),
            FieldDef::char("partner_cc")
                .string("Cc (Partners)")
                .help("Comma-separated ids of recipient Cc partners (placeholders may be used here)"),
            FieldDef::char("reply_to").string("Reply To Address"),
            // content
            // Python: `render_engine='qweb', render_options={'post_process': True}`
            // — no `FieldDef` parameter yet (dropped, see the status file).
            FieldDef::html("body_html")
                .string("Body")
                .translate(true)
                .prefetch(true)
                .sanitize(odoo_orm::fields::SanitizeSpec::EmailOutgoing),
            FieldDef::many2many(
                "attachment_ids",
                "ir.attachment",
                "email_template_attachment_rel",
                "email_template_id",
                "attachment_id",
            )
            .string("Attachments")
            .bypass_search_access(true),
            FieldDef::many2many(
                "report_template_ids",
                "ir.actions.report",
                "mail_template_ir_actions_report_rel",
                "mail_template_id",
                "ir_actions_report_id",
            )
            .string("Dynamic Reports")
            .domain(DomainSpec::from("[('model', '=', model)]")),
            FieldDef::char("email_layout_xmlid").string("Email Notification Layout").copy(false),
            FieldDef::boolean("email_layout_force_header").string("Force Header").default(v!(false)).help(
                "If checked, the header will be always shown in the email body when this template is used withnotification layout.",
            ),
            FieldDef::boolean("email_layout_force_footer").string("Force Footer").default(v!(false)).help(
                "If checked, the footer will be always shown in the email body when this template is used withnotification layout.",
            ),
            // options
            FieldDef::many2one("mail_server_id", "ir.mail_server")
                .string("Outgoing Mail Server")
                .readonly(false)
                .index(odoo_orm::fields::IndexSpec::BTreeNotNull)
                .help(
                    "Optional preferred server for outgoing mails. If not set, the highest priority one will be used.",
                ),
            FieldDef::char("scheduled_date").string("Scheduled Date").help(
                "If set, the queue manager will send the email after the date. If not set, the email will be send as soon as possible. You can use dynamic expression.",
            ),
            FieldDef::boolean("auto_delete").string("Auto Delete").default(v!(true)).help(
                "This option permanently removes any track of email after it's been sent, including from the Technical menu in the Settings, in order to preserve storage space of your Odoo database.",
            ),
            // contextual action
            FieldDef::many2one("ref_ir_act_window", "ir.actions.act_window")
                .string("Sidebar action")
                .readonly(true)
                .copy(false)
                .help(
                    "Sidebar action to make this template available on records of the related document model",
                ),

            // access
            FieldDef::boolean("can_write")
                .compute("_compute_can_write")
                .help("The current user can edit the template."),
            FieldDef::boolean("is_template_editor").compute("_compute_is_template_editor"),

            // view display
            FieldDef::boolean("has_dynamic_reports").compute("_compute_has_dynamic_reports"),
            FieldDef::boolean("has_mail_server").compute("_compute_has_mail_server"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("default_get", computes::default_get).model(),
            Method::new("_get_non_abstract_models_domain", computes::_get_non_abstract_models_domain),
            // @api.depends('model')
            Method::new("_compute_has_dynamic_reports", computes::_compute_has_dynamic_reports)
                .depends(&["model"]),
            Method::new("_compute_has_mail_server", computes::_compute_has_mail_server),
            // Overrides of mail.render.mixin
            // @api.depends('model')
            Method::new("_compute_render_model", computes::_compute_render_model).depends(&["model"]),
            // @api.depends_context('uid')
            Method::new("_compute_can_write", computes::_compute_can_write).depends_context(&["uid"]),
            // @api.depends_context('uid')
            Method::new("_compute_is_template_editor", computes::_compute_is_template_editor)
                .depends_context(&["uid"]),
            // @api.depends('active', 'description')
            Method::new("_compute_template_category", computes::_compute_template_category)
                .depends(&["active", "description"]),
            // @api.model
            Method::new("_search_template_category", computes::_search_template_category).model(),
            // @api.onchange("model")
            Method::new("_onchange_model", computes::_onchange_model).onchange(&["model"]),
            // ------------------------------------------------------------
            // CRUD
            // ------------------------------------------------------------
            Method::new("_fix_attachment_ownership", crud::_fix_attachment_ownership),
            Method::new("_check_abstract_models", crud::_check_abstract_models),
            Method::new("_check_can_be_rendered", crud::_check_can_be_rendered),
            Method::new("_get_dynamic_field_names", crud::_get_dynamic_field_names),
            // @api.model_create_multi
            Method::new("create", crud::create).create_multi(),
            Method::new("write", crud::write),
            Method::new("unlink", crud::unlink),
            Method::new("copy", crud::copy),
            Method::new("unlink_action", crud::unlink_action),
            Method::new("create_action", crud::create_action),
            Method::new("action_open_mail_preview", crud::action_open_mail_preview),
            // ------------------------------------------------------------
            // MESSAGE/EMAIL VALUES GENERATION
            // ------------------------------------------------------------
            Method::new("_generate_template_attachments", generate::_generate_template_attachments),
            Method::new("_generate_template_recipients", generate::_generate_template_recipients),
            Method::new("_generate_template_scheduled_date", generate::_generate_template_scheduled_date),
            Method::new("_generate_template_static_values", generate::_generate_template_static_values),
            Method::new("_generate_template", generate::_generate_template),
            Method::new("_parse_partner_list_ids", generate::_parse_partner_list_ids),
            // ------------------------------------------------------------
            // EMAIL
            // ------------------------------------------------------------
            Method::new("_send_check_access", send::_send_check_access),
            Method::new("send_mail", send::send_mail),
            Method::new("send_mail_batch", send::send_mail_batch),
            Method::new("_prepare_custom_email_values", send::_prepare_custom_email_values),
            Method::new("_has_post_access", send::_has_post_access),
            Method::new(
                "_has_unsafe_expression_template_qweb",
                send::_has_unsafe_expression_template_qweb,
            ),
            Method::new(
                "_has_unsafe_expression_template_inline_template",
                send::_has_unsafe_expression_template_inline_template,
            ),
            Method::new("_expression_is_default", send::_expression_is_default),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailTemplate)]
}
