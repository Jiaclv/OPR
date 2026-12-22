//! Port of `odoo/addons/account/wizard/account_move_send_wizard.py` (unit
//! account-wiz-account_move_send_wizard): `AccountMoveSendWizard`
//! (`account.move.send.wizard`), the transient wizard that handles the sending
//! of a single invoice. It inherits `account.move.send` (the shared sending
//! functions, unit account-mdl-account_move_send) and `mail.composer.mixin`
//! (the mail template/subject/body fields, unit mail).
//!
//! The method bodies live in the submodules next to this file, following the
//! sections of the Python file:
//! - [`computes`]: the "DEFAULTS", "COMPUTE METHODS", "CONSTRAINS" and
//!   "HELPERS" sections — `default_get`, every `_compute_*` / `_inverse_*`,
//!   `_check_move_id_constraints` and `_get_selected_checkboxes`;
//! - [`actions`]: the "BUSINESS METHODS" and "BUSINESS ACTIONS" sections —
//!   `_get_sending_settings`, `_update_preferred_settings`,
//!   `open_template_creation_wizard`, `create_mail_template`,
//!   `cancel_save_template`, `_action_download` and `action_send_and_print`.
//!
//! The methods inherited from `account.move.send` / `mail.composer.mixin`
//! (`_get_alerts`, `_get_default_*`, `_is_applicable_*`, `_display_attachments_widget`,
//! `_generate_and_send_invoices`, ...) are called dynamically, as Python does;
//! where a Python parameter is a recordset the dynamic call carries its ids
//! instead (`Records` cannot travel inside a `Value` — see the status file).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_tools::misc::LangInfo;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldArgs, FieldDef, SelectionSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

#[cfg(test)]
#[path = "account_move_send_wizard/tests.rs"]
mod tests;
#[path = "account_move_send_wizard/actions.rs"]
mod actions;
#[path = "account_move_send_wizard/computes.rs"]
mod computes;

// The method implementations of the submodules, for `methods()` below.
use actions::*;
use computes::*;

// ---------------------------------------------------------------------------
// Shared helpers (the conventions of the dynamic calls between units).
// ---------------------------------------------------------------------------

/// The ids of a recordset as the `Value` a dynamic call carries (a recordset
/// cannot travel through `call`, contract §14). An empty recordset gives
/// `False`, like a falsy Python recordset; a not-yet-saved record is an error.
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ));
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The ids of a dynamic-call argument (an id, a list of ids or a falsy value).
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

/// Python `.ids`: the database ids of a recordset (new ids are skipped, like
/// Python's `.ids` of a record under construction).
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect()
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict or a
/// field assignment carries (Python `.id`: `False` when the recordset is
/// empty).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

/// The value of a dynamic-call result known to carry a value (`Ret::None`
/// reads as the falsy `False`; a recordset result reads as its ids).
pub(crate) fn call_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => model.browse(ids_of_value(&value)),
    }
}

/// The object of a dynamic-call result that carries one (`Ret::None` reads as
/// the empty dict).
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => Ok(value.as_object().cloned().unwrap_or_default()),
        Ret::None => Ok(Object::new()),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// Python `x or []` for a `Json` field value: the value when truthy, an empty
/// list otherwise.
pub(crate) fn or_empty_seq(value: &Value) -> Value {
    if value.is_truthy() {
        value.clone()
    } else {
        v!([])
    }
}

/// Python `x or {}` for a `Json` field value: the value when truthy, an empty
/// dict otherwise.
pub(crate) fn or_empty_object(value: &Value) -> Value {
    if value.is_truthy() {
        value.clone()
    } else {
        v!({})
    }
}

/// Python `a or b`.
pub(crate) fn py_or(a: &Value, b: &Value) -> Value {
    if a.is_truthy() {
        a.clone()
    } else {
        b.clone()
    }
}

/// Python `(a or []) + (b or [])`: the items of ``a`` then the items of ``b``
/// (both falsy values give the empty list).
pub(crate) fn concat_seq(a: &Value, b: &Value) -> Value {
    let mut items: Vec<Value> = a.as_slice().unwrap_or(&[]).to_vec();
    items.extend(b.as_slice().unwrap_or(&[]).iter().cloned());
    Value::from_vec(items)
}

/// `d[key]` for a `Value` dict (Python raises `KeyError` on a missing key).
pub(crate) fn req_key<'a>(object: &'a Value, key: &str) -> OdooResult<&'a Value> {
    object
        .get(key)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
}

/// The key the `moves_data` / `invoices_data` dicts carry for a move record.
/// Python keys them by recordsets; a `Value` object has string keys, so the
/// port keys them by the record id (the database id, or the display of a new
/// id). The `account.move.send` unit resolves its records against the same
/// keys.
pub(crate) fn move_data_key(recs: &Records) -> OdooResult<String> {
    Ok(match recs.id()? {
        Id::Db(id) => id.to_string(),
        id => id.to_value().to_string(),
    })
}

/// The `LangInfo` of a `res.lang` data dict (`None` when the record has no
/// usable `code`).
fn lang_info_of_data(data: &Object) -> Option<LangInfo> {
    let field = |key: &str| data.get(key).map(Value::to_string);
    Some(LangInfo {
        id: data.get("id").and_then(Value::as_i64).unwrap_or(0),
        code: data.get("code")?.as_str()?.to_string(),
        date_format: field("date_format").unwrap_or_default(),
        time_format: field("time_format").unwrap_or_default(),
        decimal_point: field("decimal_point").unwrap_or_default(),
        thousands_sep: field("thousands_sep").unwrap_or_default(),
        grouping: field("grouping").unwrap_or_default(),
    })
}

/// `tools.misc.get_lang(self.env)` (misc.py:1277): the language data of the
/// environment. The Python fallback chain (given code, context lang, user
/// lang, company partner lang, then english or the first installed language)
/// is reduced to the context lang, then `en_US`, then the built-in `en_US`
/// data, like the other account units' helpers (`odoo_tools::misc::get_lang`
/// needs `env['res.lang']` and is the caller's job in the port).
pub(crate) async fn get_lang(recs: &Records) -> OdooResult<LangInfo> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(code) = recs.env().lang().await? {
        candidates.push(code);
    }
    candidates.push("en_US".to_string());
    for code in candidates {
        let kwargs = vals! {"code": code};
        if let Ret::Value(data) = recs.model("res.lang").call("_get_data", &[], &kwargs).await? {
            if let Some(info) = lang_info_of_data(data.as_object().unwrap_or(&Object::new())) {
                return Ok(info);
            }
        }
    }
    Ok(LangInfo::default_en_us())
}

/// `fields.One2many(comodel_name=...)` without `inverse_name`: legal for a
/// computed field (Python only needs the inverse on stored ones,
/// fields_relational.py:919-945). The builder of `FieldDef` always sets one,
/// so the one2many args are written by hand here.
pub(crate) fn one2many_no_inverse(name: &str, comodel: &str) -> FieldDef {
    let mut field = FieldDef::one2many(name, comodel, ""); // the empty inverse is replaced below
    field.args = FieldArgs::One2many {
        comodel: Some(comodel.to_string()),
        inverse_name: None, // Python: no `inverse_name`
        domain: DomainSpec::None,
        context: None,
        check_company: None,
        bypass_search_access: None,
    };
    field
}

// ---------------------------------------------------------------------------
// `AccountMoveSendWizard` (account_move_send_wizard.py:9-87).
// ---------------------------------------------------------------------------

/// `class AccountMoveSendWizard(models.TransientModel)` (account_move_send_wizard.py:9):
/// "Wizard that handles the sending a single invoice."
pub struct AccountMoveSendWizard;

impl ModelDef for AccountMoveSendWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'account.move.send.wizard'`,
        // `_inherit = ['account.move.send', 'mail.composer.mixin']` — the
        // `_name` is kept (the redefinition case of contract §4).
        ModelMeta {
            inherit: vec!["account.move.send".into(), "mail.composer.mixin".into()],
            ..ModelMeta::new("account.move.send.wizard")
                .description("Send Invoice Wizard") // _description
                .transient()
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("move_id", "account.move").required(true),
            FieldDef::many2one("company_id", "res.company").related("move_id.company_id"),
            FieldDef::json("alerts").compute("_compute_alerts"),
            FieldDef::json("sending_methods")
                .compute("_compute_sending_methods")
                .inverse("_inverse_sending_methods"),
            FieldDef::json("sending_method_checkboxes")
                .compute("_compute_sending_method_checkboxes")
                .precompute(true)
                .readonly(false)
                .store(true),
            // Technical field to display the attachments widget
            FieldDef::boolean("display_attachments_widget").compute("_compute_display_attachments_widget"),
            FieldDef::json("extra_edis")
                .compute("_compute_extra_edis")
                .inverse("_inverse_extra_edis"),
            FieldDef::json("extra_edi_checkboxes")
                .compute("_compute_extra_edi_checkboxes")
                .precompute(true)
                .readonly(false)
                .store(true),
            // `selection=lambda self: self.env['res.partner']._fields['invoice_edi_format'].selection`
            // — the selection of the partner field, resolved on demand like
            // the lambda (`_selection_invoice_edi_format` in computes.rs).
            FieldDef::selection("invoice_edi_format", SelectionSpec::Method("_selection_invoice_edi_format"))
                .compute("_compute_invoice_edi_format"),
            FieldDef::many2one("pdf_report_id", "ir.actions.report")
                .string("Invoice report")
                .domain("[('id', 'in', available_pdf_report_ids)]")
                .compute("_compute_pdf_report_id")
                .readonly(false)
                .store(true),
            one2many_no_inverse("available_pdf_report_ids", "ir.actions.report")
                .compute("_compute_available_pdf_report_ids"),
            FieldDef::boolean("display_pdf_report_id").compute("_compute_display_pdf_report_id"),
            // MAIL
            // Template: override mail.composer.mixin field (the comodel stays
            // `mail.template`, inherited from the mixin).
            FieldDef::many2one("template_id", "mail.template")
                .domain("[('model', '=', 'account.move')]")
                .compute("_compute_template_id")
                .compute_sudo(true)
                .readonly(false)
                .store(true),
            // Language: override mail.composer.mixin field
            FieldDef::char("lang")
                .compute("_compute_lang")
                .precompute(false)
                .compute_sudo(true),
            FieldDef::many2many("mail_partner_ids", "res.partner", "", "", "")
                // Python leaves `relation`/`column1`/`column2` to the ORM
                // defaults (`account_move_send_wizard_res_partner_rel`, the
                // tables in alphabetical order — fields_relational.py:1322).
                .string("To")
                .compute("_compute_mail_partners")
                .store(true)
                .readonly(false),
            FieldDef::json("mail_attachments_widget")
                .compute("_compute_mail_attachments_widget")
                .store(true)
                .readonly(false),
            FieldDef::json("attachments_not_supported").compute("_compute_attachments_not_supported"),
            FieldDef::char("model")
                .string("Related Document Model")
                .compute("_compute_model")
                .readonly(false)
                .store(true),
            FieldDef::text("res_ids")
                .string("Related Document IDs")
                .compute("_compute_res_ids")
                .readonly(false)
                .store(true),
            FieldDef::char("template_name").string("Template Name"), // used when saving a new mail template
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // DEFAULTS
            Method::new("default_get", default_get).model(), // EXTENDS 'base'
            // COMPUTE METHODS
            Method::new("_compute_alerts", _compute_alerts)
                .depends(&["sending_methods", "extra_edis", "mail_partner_ids"]),
            Method::new("_compute_sending_methods", _compute_sending_methods).depends(&["sending_method_checkboxes"]),
            Method::new("_inverse_sending_methods", _inverse_sending_methods),
            Method::new("_compute_sending_method_checkboxes", _compute_sending_method_checkboxes).depends(&["move_id"]),
            Method::new("_compute_display_attachments_widget", _compute_display_attachments_widget)
                .depends(&["invoice_edi_format", "extra_edis"]),
            Method::new("_compute_extra_edis", _compute_extra_edis).depends(&["extra_edi_checkboxes"]),
            Method::new("_inverse_extra_edis", _inverse_extra_edis),
            Method::new("_compute_extra_edi_checkboxes", _compute_extra_edi_checkboxes).depends(&["move_id"]),
            Method::new("_compute_invoice_edi_format", _compute_invoice_edi_format)
                .depends(&["move_id", "sending_methods"]),
            Method::new("_compute_pdf_report_id", _compute_pdf_report_id).depends(&["move_id"]),
            Method::new("_compute_available_pdf_report_ids", _compute_available_pdf_report_ids).depends(&["move_id"]),
            Method::new("_compute_display_pdf_report_id", _compute_display_pdf_report_id).depends(&["move_id"]),
            Method::new("_compute_template_id", _compute_template_id).depends(&["move_id"]),
            Method::new("_compute_lang", _compute_lang).depends(&["template_id"]), // OVERRIDE 'mail.composer.mixin'
            Method::new("_compute_mail_partners", _compute_mail_partners).depends(&["template_id", "lang"]),
            Method::new("_compute_subject", _compute_subject).depends(&["template_id", "lang"]), // OVERRIDE 'mail.composer.mixin'
            Method::new("_compute_body", _compute_body).depends(&["template_id", "lang"]),       // OVERRIDE 'mail.composer.mixin'
            Method::new("_compute_mail_attachments_widget", _compute_mail_attachments_widget).depends(&[
                "template_id",
                "invoice_edi_format",
                "extra_edis",
                "pdf_report_id",
            ]),
            // Similar of mail.compose.message
            Method::new("_compute_res_ids", _compute_res_ids).depends(&["template_id"]),
            // Similar of mail.compose.message
            Method::new("_compute_model", _compute_model).depends(&["template_id"]),
            // Similar of mail.compose.message
            Method::new("_compute_can_edit_body", _compute_can_edit_body).depends(&["sending_methods"]),
            // Fake trigger otherwise not computed in new mode
            Method::new("_compute_render_model", _compute_render_model).depends(&["model"]), // OVERRIDE 'mail.composer.mixin'
            Method::new("_compute_attachments_not_supported", _compute_attachments_not_supported)
                .depends(&["invoice_edi_format", "mail_attachments_widget"]),
            // CONSTRAINS
            Method::new("_check_move_id_constraints", _check_move_id_constraints).constrains(&["move_id"]),
            // HELPERS
            Method::new("_get_selected_checkboxes", _get_selected_checkboxes).model(),
            // BUSINESS METHODS
            Method::new("_get_sending_settings", _get_sending_settings),
            Method::new("_update_preferred_settings", _update_preferred_settings),
            // BUSINESS ACTIONS
            Method::new("_action_download", _action_download).model(),
            Method::new("open_template_creation_wizard", open_template_creation_wizard),
            Method::new("create_mail_template", create_mail_template),
            Method::new("cancel_save_template", cancel_save_template),
            Method::new("action_send_and_print", action_send_and_print),
            // The `selection` lambda of `invoice_edi_format`, registered as a
            // method for `SelectionSpec::Method` (see computes.rs).
            Method::new("_selection_invoice_edi_format", _selection_invoice_edi_format).model(),
        ]
    }
}

/// The classes of this unit file, for `wizard::all()`, in the order the Python
/// file registers them.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountMoveSendWizard)]
}
