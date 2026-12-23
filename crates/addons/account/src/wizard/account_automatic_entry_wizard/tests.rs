//! Tests of the wizards ported by unit account-wiz-account_automatic_entry_wizard.
//!
//! The Python files have no doctests; the expectations below come from the
//! Python source itself. They run on a no-database fixture (`Registry::init` +
//! `Environment::new(Cursor::null(..), SUPERUSER_ID, ..)`): the unit models
//! carry their fields and methods, the comodels the fields the wizards read,
//! and the helpers the Python inherits or calls across units are stand-ins
//! (`account.move._get_html_link`,
//! `mail.compose.message._evaluate_res_ids`, `res.currency.round/is_zero/
//! _convert`, `res.lang.get_installed/_get_data`, `ir.default._get_model_defaults`,
//! the `account.move.send` helpers of the batch wizard, ...), following the
//! fixture patterns of the odoo-orm tests and the other account wizard units.
//! The paths that need a live cursor (`_action_merge`'s SQL, `env.ref`,
//! `_do_action_*`'s `create`) are compile-checked only — see the status file.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::fields::SelectionSpec;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;

use super::{
    format_braces, html_escape_str, json_dumps, json_loads, key_string, percent_substitute,
    percent_substitute_pos,
};

// ---------------------------------------------------------------------------
// The stand-ins of the cross-unit helpers (the base implementation results,
// with the values the tests drive).
// ---------------------------------------------------------------------------

/// Consume every argument (the stand-ins accept whatever the wizard passes).
fn accept_all(args: &[Value], kwargs: &Object) -> OdooResult<()> {
    let mut p = Params::new(args, kwargs);
    let (_rest_args, _rest_kwargs) = p.remaining();
    p.done()
}

/// The flags the stand-ins set, for the tests to assert the call happened.
pub(super) static DANGER_ALERTS_RAISED: AtomicBool = AtomicBool::new(false);
pub(super) static INVOICES_GENERATED: AtomicBool = AtomicBool::new(false);

method! {
    /// the base `default_get`: no defaults in the fixture.
    pub async fn base_default_get(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

method! {
    /// the base `_compute_attachment_ids`: nothing in the fixture base.
    pub async fn base_compute_attachment_ids(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::None)
    }
}

method! {
    /// `mail.compose.message._evaluate_res_ids()`: the move 21.
    pub async fn evaluate_res_ids(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!([21])))
    }
}

method! {
    /// `ir.default._get_model_defaults(model)`: no company default in the
    /// fixture (the ORM tests register the same stand-in).
    pub async fn ir_default_get_model_defaults(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `res.lang.get_installed()`: English only.
    pub async fn lang_get_installed(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!([v!(["en_US", "English"])])))
    }
}

method! {
    /// `res.lang._get_data(code=...)`: the English data.
    pub async fn lang_get_data(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: String = p.get("code", String::new())?;
        p.done()?;
        Ok(Ret::Value(v!({
            "id": 1, "code": code, "date_format": "%m/%d/%Y", "time_format": "%H:%M:%S",
            "decimal_point": ".", "thousands_sep": ",", "grouping": v!([3, 0]),
        })))
    }
}

method! {
    /// `res.lang._lang_get(code)`: the language is installed.
    pub async fn lang_get(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `res.currency.round(amount)`: two decimals (the fixture avoids ties).
    pub async fn currency_round_fn(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount: f64 = p.get("amount", 0.0)?;
        p.done()?;
        let places = recs.get("decimal_places").await?.as_i64().unwrap_or(2) as i32;
        let factor = 10f64.powi(places);
        Ok(Ret::Value(Value::from((amount * factor).round() / factor)))
    }
}

method! {
    /// `res.currency.is_zero(amount)`: exactly zero (the fixture values avoid
    /// the rounding unit).
    pub async fn currency_is_zero_fn(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount: f64 = p.get("amount", 0.0)?;
        p.done()?;
        Ok(Ret::Value(Value::from(amount == 0.0)))
    }
}

method! {
    /// `res.currency._convert(from_amount, to_currency, company, date)`: the
    /// rate 1 of the fixture.
    pub async fn currency_convert_fn(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let from_amount: f64 = p.get("from_amount", 0.0)?;
        p.done()?;
        Ok(Ret::Value(Value::from(from_amount)))
    }
}

method! {
    /// `mail.thread._get_html_link(title=None)`: the fixture link of the record.
    pub async fn move_html_link(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        recs.ensure_one()?;
        let id = recs.id()?.to_value();
        Ok(Ret::Value(Value::from(format!(
            "<a href=# data-oe-model='{}' data-oe-id='{id}'>link</a>",
            recs.model_name()
        ))))
    }
}

method! {
    /// `account.move._get_lock_date_message(date, with_message)`: none in the
    /// fixture.
    pub async fn no_lock_date_message(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `account.move._get_violated_lock_dates(date, with_message)`: none in
    /// the fixture.
    pub async fn no_violated_lock_dates(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `account.move._get_accounting_date(date, with_message)`: the date itself.
    pub async fn accounting_date(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", Value::Bool(false))?;
        let _with_message: bool = p.get("with_message", false)?;
        p.done()?;
        Ok(Ret::Value(date))
    }
}

method! {
    /// `account.move.is_invoice(include_receipts)`: false in the fixture.
    pub async fn not_invoice(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `account.move._reverse_moves(default_values_list, cancel)`: one
    /// reversal move per move of the batch (the ids 100, 101, ...; the test
    /// caches their names, a database create cannot run on the null cursor).
    pub async fn reverse_moves_fn(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        let count = args.first().and_then(Value::as_slice).map(<[Value]>::len).unwrap_or(0);
        let ids: Vec<odoo_orm::identifiers::Id> =
            (0..count as i64).map(|index| odoo_orm::identifiers::Id::Db(100 + index)).collect();
        Ok(Ret::Records(recs.model("account.move").browse(ids)))
    }
}

method! {
    /// `ir.attachment.copy(default)`: the fixture copy answers the attachment
    /// 90 (a database create cannot run on the null cursor).
    pub async fn attachment_copy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Records(recs.model("ir.attachment").browse(vec![odoo_orm::identifiers::Id::Db(90)])))
    }
}

method! {
    /// `account.move._compute_partner_bank_id()`: nothing in the fixture.
    pub async fn compute_partner_bank(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::None)
    }
}

method! {
    /// `account.move._message_log_batch(bodies)`: nothing in the fixture.
    pub async fn message_log_batch(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::None)
    }
}

// The stand-ins of the `account.move.send` helpers (the batch wizard inherits
// them through `_inherit = ['account.move.send']`).

method! {
    /// `account.move.send._get_all_extra_edis()`: none in base account.
    pub async fn no_extra_edis(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `account.move.send._get_default_extra_edis(move)`: none in base account.
    pub async fn no_default_edis(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `account.move.send._get_default_sending_methods(move)`: email.
    pub async fn default_sending_methods(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!(["email"])))
    }
}

method! {
    /// `account.move.send._get_default_invoice_edi_format(move, sending_methods)`.
    pub async fn default_edi_format(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!("facturx")))
    }
}

method! {
    /// `account.move.send._get_applicable_sending_methods(move, settings)`:
    /// email and manual.
    pub async fn applicable_sending_methods(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!(["email", "manual"])))
    }
}

method! {
    /// `account.move.send._get_alerts(moves, moves_data)`: no alerts.
    pub async fn no_alerts(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `account.move.send._check_move_constraints(moves)`: no constraint.
    pub async fn no_move_constraints(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::None)
    }
}

method! {
    /// `account.move.send._raise_danger_alerts(alerts)`: flags the call.
    pub async fn raise_danger_alerts(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        DANGER_ALERTS_RAISED.store(true, Ordering::SeqCst);
        Ok(Ret::None)
    }
}

method! {
    /// `account.move.send._generate_and_send_invoices(moves, **settings)`:
    /// flags the call.
    pub async fn generate_and_send(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        INVOICES_GENERATED.store(true, Ordering::SeqCst);
        Ok(Ret::None)
    }
}

method! {
    /// `ir.model.fields.get_field_selection(model, field)`: no translation
    /// override (the static labels are used).
    pub async fn get_field_selection(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `res.lang._get_active_by('code')`: the active languages of the fixture.
    pub async fn lang_get_active_by(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!({"en_US": true})))
    }
}

// ---------------------------------------------------------------------------
// The no-database fixture.
// ---------------------------------------------------------------------------

/// Add a field to a class, the way the registry setup would resolve it.
pub(super) fn add_field(class: &mut ModelClass, field: FieldDef) {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(class.name.as_str(), &name);
    class.fields.insert(name, field);
}

/// Register one method on a class.
pub(super) fn add_method(class: &mut ModelClass, method: Method) {
    let chain = Arc::new(MethodChain::from_methods(vec![method]));
    class.methods.insert(chain.get(0).expect("non-empty chain").name.to_string(), chain);
}

/// The log-access fields every model carries (`_log_access = True`).
pub(super) fn log_access_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::many2one("create_uid", "res.users"),
        FieldDef::datetime("create_date"),
        FieldDef::many2one("write_uid", "res.users"),
        FieldDef::datetime("write_date"),
    ]
}

/// A minimal model class: the `id` field plus the given ones and methods.
pub(super) fn simple_class(name: &str, fields: Vec<FieldDef>, methods: Vec<Method>) -> ModelClass {
    let mut class = ModelClass::new(name, ModelMeta::new(name));
    add_field(&mut class, FieldDef::id());
    for field in log_access_fields() {
        add_field(&mut class, field);
    }
    for field in fields {
        add_field(&mut class, field);
    }
    // the base methods of the ORM (the registry prepends them to every
    // model's chain; `check_access` passes in superuser mode)
    for method in odoo_orm::models::base_model_methods() {
        add_method(&mut class, method);
    }
    for method in methods {
        add_method(&mut class, method);
    }
    resolve_m2m_relations(&mut class);
    class
}

/// Resolve the implicit many2many relation/column names the way
/// `many2many_setup_relation` does at registry setup (the tables in
/// alphabetical order, the columns `<table>_id`), so that a cache miss can
/// build its SQL.
pub(super) fn resolve_m2m_relations(class: &mut ModelClass) {
    let table = class.table();
    for field in class.fields.values_mut() {
        if let odoo_orm::fields::FieldArgs::Many2many {
            comodel: Some(comodel),
            relation,
            column1,
            column2,
            ..
        } = &mut field.args
        {
            let comodel_table = comodel.replace('.', "_");
            let mut tables = vec![table.clone(), comodel_table.clone()];
            tables.sort();
            if relation.as_deref().unwrap_or("").is_empty() {
                if tables[0] != tables[1] {
                    *relation = Some(format!("{}_{}_rel", tables[0], tables[1]));
                } else {
                    // a self-referential m2m needs an explicit relation; the
                    // fixture falls back on the field name
                    *relation = Some(format!("{table}_{}_rel", field.name));
                }
            }
            if column1.as_deref().unwrap_or("").is_empty() {
                *column1 = Some(format!("{table}_id"));
            }
            if column2.as_deref().unwrap_or("").is_empty() {
                *column2 = Some(format!("{comodel_table}_id"));
            }
        }
    }
}

/// The fixture: the seven unit classes (their fields, their methods and the
/// stand-ins of the helpers they inherit) on a registry holding the comodels
/// the wizards read.
pub(super) async fn fixture(name: &str, context: Object) -> Environment {
    let mut registry = Registry::init(name, Vec::new());

    // the unit classes, with their fields and methods
    for def in super::defs() {
        let meta = def.meta();
        let model_name = meta.name.clone().expect("unit class has a _name");
        let mut class = ModelClass::new(&model_name, meta);
        add_field(&mut class, FieldDef::id());
        for field in log_access_fields() {
            add_field(&mut class, field);
        }
        for field in def.fields() {
            add_field(&mut class, field);
        }
        // the `mail.compose.message` fields the extension reads (Python
        // inherits them through `_inherit = ['mail.compose.message']`)
        if model_name == "mail.compose.message" {
            add_field(&mut class, FieldDef::char("model"));
            add_field(&mut class, FieldDef::many2many("attachment_ids", "ir.attachment", "", "", ""));
        }
        // the `mail.compose.message` stand-in the EXTENDS calls
        if model_name == "mail.compose.message" {
            add_method(&mut class, Method::new("_evaluate_res_ids", evaluate_res_ids));
        }
        resolve_m2m_relations(&mut class);
        for unit_method in odoo_orm::models::base_model_methods() {
            add_method(&mut class, unit_method);
        }
        let unit_methods = def.methods();
        for method in &unit_methods {
            add_method(&mut class, method.clone());
        }
        // the `account.move.send` helpers the batch wizard inherits (Python
        // reaches them through `_inherit = ['account.move.send']`)
        if model_name == "account.move.send.batch.wizard" {
            for stand_in in [
                Method::new("_get_all_extra_edis", no_extra_edis),
                Method::new("_get_default_extra_edis", no_default_edis),
                Method::new("_get_default_sending_methods", default_sending_methods),
                Method::new("_get_default_invoice_edi_format", default_edi_format),
                Method::new("_get_applicable_sending_methods", applicable_sending_methods),
                Method::new("_get_alerts", no_alerts),
                Method::new("_check_move_constraints", no_move_constraints),
                Method::new("_raise_danger_alerts", raise_danger_alerts),
                Method::new("_generate_and_send_invoices", generate_and_send),
            ] {
                add_method(&mut class, stand_in);
            }
        }
        // the chains with a base implementation below the unit one (the
        // `default_get` overrides and the mail compose EXTENDS)
        let chains: &[(&str, Method)] = match model_name.as_str() {
            "account.automatic.entry.wizard"
            | "account.merge.wizard"
            | "account.move.reversal"
            | "account.move.send.batch.wizard" => &[("default_get", Method::new("default_get", base_default_get))],
            "mail.compose.message" => {
                &[("_compute_attachment_ids", Method::new("_compute_attachment_ids", base_compute_attachment_ids))]
            }
            _ => &[],
        };
        for (method_name, base) in chains {
            let unit = unit_methods.iter().find(|m| m.name == *method_name).expect("unit method").clone();
            let chain = Arc::new(MethodChain::from_methods(vec![unit, base.clone()]));
            class.methods.insert(method_name.to_string(), chain);
        }
        registry.set_model(&model_name, Arc::new(class));
    }

    // account.move, with the fields the wizards read and the stand-ins of the
    // methods they call
    registry.set_model(
        "account.move",
        Arc::new(simple_class(
            "account.move",
            vec![
                FieldDef::char("name"),
                FieldDef::char("state"),
                FieldDef::char("move_type"),
                FieldDef::date("date"),
                FieldDef::date("invoice_date"),
                FieldDef::many2one("journal_id", "account.journal"),
                FieldDef::many2one("partner_id", "res.partner"),
                FieldDef::many2one("invoice_pdf_report_id", "ir.attachment"),
                FieldDef::many2one("invoice_payment_term_id", "account.payment.term"),
                FieldDef::many2one("invoice_user_id", "res.users"),
                FieldDef::char("invoice_origin"),
                FieldDef::float("invoice_currency_rate"),
                FieldDef::monetary("amount_residual", "currency_id"),
                FieldDef::many2one("currency_id", "res.currency"),
                FieldDef::many2one("message_main_attachment_id", "ir.attachment"),
                FieldDef::many2one("company_id", "res.company"),
                FieldDef::many2one("automatic_entry_default_journal_id", "account.journal"),
            ],
            vec![
                Method::new("_get_html_link", move_html_link),
                Method::new("_get_lock_date_message", no_lock_date_message),
                Method::new("_get_violated_lock_dates", no_violated_lock_dates),
                Method::new("_get_accounting_date", accounting_date),
                Method::new("is_invoice", not_invoice),
                Method::new("_reverse_moves", reverse_moves_fn),
                Method::new("_compute_partner_bank_id", compute_partner_bank),
                Method::new("_message_log_batch", message_log_batch),
            ],
        )),
    );
    // account.move.line
    registry.set_model(
        "account.move.line",
        Arc::new(simple_class(
            "account.move.line",
            vec![
                FieldDef::many2one("move_id", "account.move"),
                FieldDef::many2one("account_id", "account.account"),
                FieldDef::many2one("partner_id", "res.partner"),
                FieldDef::many2one("company_id", "res.company"),
                FieldDef::many2one("currency_id", "res.currency"),
                FieldDef::float("balance"),
                FieldDef::float("debit"),
                FieldDef::float("credit"),
                FieldDef::float("amount_currency"),
                FieldDef::date("date"),
                FieldDef::char("name"),
                FieldDef::char("display_type"),
                FieldDef::boolean("reconciled"),
                FieldDef::json("analytic_distribution"),
            ],
            Vec::new(),
        )),
    );
    // account.account, with the account_type selection the merge wizard reads
    registry.set_model(
        "account.account",
        Arc::new(simple_class(
            "account.account",
            vec![
                FieldDef::selection(
                    "account_type",
                    SelectionSpec::Static(vec![
                        ("asset_fixed".to_string(), "Fixed Assets".to_string()),
                        ("asset_current".to_string(), "Current Assets".to_string()),
                        ("asset_receivable".to_string(), "Receivable".to_string()),
                        ("liability_payable".to_string(), "Payable".to_string()),
                        ("asset_bank".to_string(), "Bank".to_string()),
                        ("asset_cash".to_string(), "Cash".to_string()),
                        ("income".to_string(), "Income".to_string()),
                        ("expense".to_string(), "Expenses".to_string()),
                    ]),
                ),
                FieldDef::boolean("non_trade"),
                FieldDef::many2one("currency_id", "res.currency"),
                FieldDef::boolean("reconcile"),
                FieldDef::boolean("active"),
                FieldDef::char("name"),
                FieldDef::char("display_name"),
                FieldDef::many2many("company_ids", "res.company", "", "", ""),
            ],
            Vec::new(),
        )),
    );
    // res.company
    registry.set_model(
        "res.company",
        Arc::new(simple_class(
            "res.company",
            vec![
                FieldDef::char("name"),
                FieldDef::many2one("currency_id", "res.currency"),
                FieldDef::many2one("root_id", "res.company"),
                FieldDef::many2many("parent_ids", "res.company", "", "", ""),
                FieldDef::many2one("partner_id", "res.partner"),
                FieldDef::many2one("automatic_entry_default_journal_id", "account.journal"),
                FieldDef::many2one("expense_accrual_account_id", "account.account"),
                FieldDef::many2one("revenue_accrual_account_id", "account.account"),
            ],
            Vec::new(),
        )),
    );
    // res.currency, with the rounding stand-ins
    registry.set_model(
        "res.currency",
        Arc::new(simple_class(
            "res.currency",
            vec![
                FieldDef::char("name"),
                FieldDef::char("symbol"),
                FieldDef::char("position"),
                FieldDef::integer("decimal_places"),
            ],
            vec![
                Method::new("round", currency_round_fn),
                Method::new("is_zero", currency_is_zero_fn),
                Method::new("_convert", currency_convert_fn),
            ],
        )),
    );
    // res.partner, with the selections the batch wizard reads
    registry.set_model(
        "res.partner",
        Arc::new(simple_class(
            "res.partner",
            vec![
                FieldDef::char("name"),
                FieldDef::char("email"),
                FieldDef::char("lang"),
                FieldDef::selection(
                    "autopost_bills",
                    SelectionSpec::Static(vec![
                        ("ask".to_string(), "Ask".to_string()),
                        ("always".to_string(), "Always".to_string()),
                        ("never".to_string(), "Never".to_string()),
                    ]),
                ),
                FieldDef::selection(
                    "invoice_sending_method",
                    SelectionSpec::Static(vec![
                        ("manual".to_string(), "Manual".to_string()),
                        ("email".to_string(), "by Email".to_string()),
                    ]),
                ),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "res.users",
        Arc::new(simple_class(
            "res.users",
            vec![
                FieldDef::many2one("partner_id", "res.partner"),
                FieldDef::many2one("company_id", "res.company"),
                FieldDef::many2many("company_ids", "res.company", "", "", ""),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "account.journal",
        Arc::new(simple_class(
            "account.journal",
            vec![
                FieldDef::char("type"),
                FieldDef::boolean("active"),
                FieldDef::many2one("company_id", "res.company"),
                FieldDef::many2one("currency_id", "res.currency"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "ir.attachment",
        Arc::new(simple_class(
            "ir.attachment",
            vec![FieldDef::integer("res_id")],
            vec![Method::new("copy", attachment_copy)],
        )),
    );
    registry.set_model(
        "account.payment.term",
        Arc::new(simple_class(
            "account.payment.term",
            vec![FieldDef::char("early_pay_discount_computation")],
            Vec::new(),
        )),
    );
    registry.set_model(
        "ir.default",
        Arc::new(simple_class(
            "ir.default",
            Vec::new(),
            vec![Method::new("_get_model_defaults", ir_default_get_model_defaults)],
        )),
    );
    registry.set_model(
        "res.lang",
        Arc::new(simple_class(
            "res.lang",
            Vec::new(),
            vec![
                Method::new("get_installed", lang_get_installed),
                Method::new("_get_data", lang_get_data),
                Method::new("_lang_get", lang_get),
                Method::new("_get_active_by", lang_get_active_by),
            ],
        )),
    );
    // `account.move.send` — the abstract mixin the synchronous sending calls
    registry.set_model(
        "account.move.send",
        Arc::new(simple_class(
            "account.move.send",
            Vec::new(),
            vec![Method::new("_generate_and_send_invoices", generate_and_send)],
        )),
    );
    registry.set_model(
        "ir.model.fields",
        Arc::new(simple_class(
            "ir.model.fields",
            Vec::new(),
            vec![Method::new("get_field_selection", get_field_selection)],
        )),
    );

    let env = Environment::new(Cursor::null(name), SUPERUSER_ID, context, true, Arc::new(registry))
        .expect("fixture environment");
    // the environment user's company (`env.company()` fallback and `get_lang`)
    let user = env.user();
    cache_value(&env, &user, "company_id", Value::Int(31)).await;
    env
}

/// The `Value::Date` of an ISO date string (`fields.Date.to_date`).
pub(super) fn date(value: &str) -> Value {
    Value::Date(odoo::value::parse_date(value).expect("date"))
}

/// A date in the future relative to today, for the `auto_post` comparisons.
pub(super) fn future_date() -> Value {
    Value::Date(odoo_orm::fields_temporal::date_today() + chrono::Duration::days(30))
}

/// A date in the past relative to today, for the `auto_post` comparisons.
pub(super) fn past_date() -> Value {
    Value::Date(odoo_orm::fields_temporal::date_today() - chrono::Duration::days(30))
}

/// A new record of a unit class (the values live in the cache, no database is
/// involved).
pub(super) async fn new_record(env: &Environment, model: &str, values: Object) -> Records {
    env.model(model).new_record(values, None, None).await.expect("new record")
}

/// Cache ``value`` for ``field`` on ``recs``, the way a fetch of stored values
/// would.
pub(super) async fn cache_value(env: &Environment, recs: &Records, field_name: &str, value: Value) {
    let field = env
        .registry()
        .get_model(recs.model_name())
        .expect("model class")
        .get_field(field_name)
        .expect("field")
        .clone();
    env.cache().set(recs, &field, value, false).await.expect("cache set");
}

/// The cached value of ``field`` on ``recs``.
pub(super) async fn cached_value(env: &Environment, recs: &Records, field_name: &str) -> Value {
    let field = env
        .registry()
        .get_model(recs.model_name())
        .expect("model class")
        .get_field(field_name)
        .expect("field")
        .clone();
    env.cache().get(recs, &field).await.expect("cache get")
}

/// The value of a call result known to carry one.
pub(super) fn value_of(ret: Ret, what: &str) -> Value {
    match ret {
        Ret::Value(value) => value,
        _ => panic!("{what} did not return a value: {ret:?}"),
    }
}

/// The seven classes of the unit, in the order of the Python files.
#[test]
fn test_defs_lists_the_seven_classes() {
    let defs = super::defs();
    let names: Vec<String> = defs.iter().map(|def| def.meta().name.clone().expect("_name")).collect();
    assert_eq!(
        names,
        vec![
            "account.automatic.entry.wizard",
            "account.autopost.bills.wizard",
            "mail.compose.message",
            "account.merge.wizard",
            "account.merge.wizard.line",
            "account.move.reversal",
            "account.move.send.batch.wizard",
        ]
    );
    // every model is transient
    for def in &defs {
        assert!(def.meta().transient, "{}", def.meta().name.clone().unwrap_or_default());
    }
    // `_check_company_auto = True` on the automatic entry wizard and the
    // reversal; the batch wizard extends `account.move.send`; the mail
    // compose redefinition extends `mail.compose.message`
    let metas: Vec<ModelMeta> = defs.iter().map(|def| def.meta()).collect();
    assert!(metas[0].check_company_auto.unwrap_or(false));
    assert!(metas[5].check_company_auto.unwrap_or(false));
    assert_eq!(metas[2].inherit, vec!["mail.compose.message"]);
    assert_eq!(metas[6].inherit, vec!["account.move.send"]);
    assert_eq!(metas[6].description.as_deref(), Some("Send Invoice Batch Wizard"));
    // the `_order` of the merge wizard line
    assert_eq!(metas[4].order.as_deref(), Some("sequence, id"));
}

/// The fields of the automatic entry wizard, in the order of the Python file.
#[test]
fn test_automatic_entry_wizard_fields() {
    let defs = super::defs();
    let fields = defs[0].fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "action", "move_data", "preview_move_data", "move_line_ids", "date", "company_id",
            "company_currency_id", "percentage", "total_amount", "journal_id",
            "account_type", "expense_accrual_account", "revenue_accrual_account",
            "lock_date_message", "destination_account_id", "display_currency_helper",
        ]
    );
    // `currency_field='company_currency_id'` on the monetary field
    let total_amount = fields.iter().find(|f| f.name == "total_amount").expect("field");
    match &total_amount.args {
        odoo_orm::fields::FieldArgs::Monetary { currency_field } => {
            assert_eq!(currency_field.as_deref(), Some("company_currency_id"));
        }
        _ => panic!("total_amount is not a monetary field"),
    }
}

// ---------------------------------------------------------------------------
// The string formatting helpers (the stand-ins of `str.format`, `Markup %
// dict` and `markupsafe.escape`).
// ---------------------------------------------------------------------------

/// `format_braces` fills the named placeholders of the cut-off templates and
/// raises on an unknown one.
#[test]
fn test_format_braces() {
    // `_("Cut-off {label} {percent}%")` — the trailing % is literal
    let formatted = format_braces(
        "Cut-off {label} {percent}%",
        &[("label", "INV/001".to_string()), ("percent", "50.00".to_string())],
    )
    .expect("format");
    assert_eq!(formatted, "Cut-off INV/001 50.00%");
    let formatted = format_braces("Cut-off {label}", &[("label", "INV/001".to_string())]).expect("format");
    assert_eq!(formatted, "Cut-off INV/001");
    // a placeholder without a given key: Python `KeyError`
    assert!(format_braces("Cut-off {label}", &[("percent", "50.00".to_string())]).is_err());
    // a given key missing from the template is ignored
    let formatted =
        format_braces("Cut-off {label}", &[("label", "a".to_string()), ("percent", "1.00".to_string())]).expect("format");
    assert_eq!(formatted, "Cut-off a");
}

/// `percent_substitute` / `percent_substitute_pos` — the `%` operator of the
/// Python templates, with `%%` for a literal percent.
#[test]
fn test_percent_substitute() {
    // the lock-date message of `_check_date`
    let formatted = percent_substitute(
        "The date selected is protected by: %(lock_date_info)s.",
        &[("lock_date_info", "User Lock Date: 01/01/2026".to_string())],
    )
    .expect("format");
    assert_eq!(formatted, "The date selected is protected by: User Lock Date: 01/01/2026.");
    // the body template of `_do_action_change_period`
    let formatted = percent_substitute(
        "%(title)s<ul><li>%(link1)s %(second)s</li></ul>",
        &[
            ("title", "t".to_string()),
            ("link1", "l1".to_string()),
            ("second", "cancelling 50.00%% of $100.00".to_string()),
        ],
    )
    .expect("format");
    assert_eq!(formatted, "t<ul><li>l1 cancelling 50.00%% of $100.00</li></ul>");
    assert!(percent_substitute("%(missing)s", &[]).is_err());
    // the two-step `Markup` of `_format_new_transfer_move_log`: `%%` becomes a
    // single `%`, leaving the `%(account_source_name)s` placeholder
    let step = percent_substitute_pos(
        "<li>%s, <strong>%%(account_source_name)s</strong></li>",
        &[html_escape_str("{amount} ({debit_credit}) from {link}")],
    )
    .expect("format");
    assert_eq!(step, "<li>{amount} ({debit_credit}) from {link}, <strong>%(account_source_name)s</strong></li>");
    let step = percent_substitute(&step, &[("account_source_name", "Account 41".to_string())]).expect("format");
    assert_eq!(step, "<li>{amount} ({debit_credit}) from {link}, <strong>Account 41</strong></li>");
    // `Markup("<strong>%s</strong>") % display_name`
    let step = percent_substitute_pos("<strong>%s</strong>", &["Dest &amp; Co".to_string()]).expect("format");
    assert_eq!(step, "<strong>Dest &amp; Co</strong>");
}

/// `html_escape_str` — the entities `markupsafe.escape` produces.
#[test]
fn test_html_escape_str() {
    assert_eq!(html_escape_str("a<b>\"c\"&'d'"), "a&lt;b&gt;&#34;c&#34;&amp;&#39;d&#39;");
}

/// `key_string` canonicalizes composite keys: equal Python dicts/tuples give
/// the same string, whatever the insertion order.
#[test]
fn test_key_string_canonicalizes() {
    let first = key_string(&v!({"b": 1, "a": 2}));
    let second = key_string(&v!({"a": 2, "b": 1}));
    assert_eq!(first, second);
    assert_eq!(key_string(&Value::Bool(false)), "false");
    assert_eq!(key_string(&v!("change_period")), "\"change_period\"");
    // tuples of ids and falsy distributions give distinct keys
    let key = key_string(&v!([2, 1, 41, false]));
    assert_eq!(key_string(&v!([2, 1, 41, Value::Bool(false)])), key);
    assert_ne!(key, key_string(&v!([2, 1, 42, false])));
}

/// `json_dumps` / `json_loads` — the JSON round trip of the `move_data` and
/// `preview_move_data` Text fields.
#[test]
fn test_json_round_trip() {
    let value = v!([v!({"move_type": "entry", "line_ids": v!([v!([0, 0, v!({"debit": 50.0})])])})]);
    let text = json_dumps(&value).expect("dumps");
    assert_eq!(json_loads(&Value::from(text.as_str())).expect("loads"), value);
    // Python `json.loads(False)` raises TypeError; so does the port
    assert!(json_loads(&Value::Bool(false)).is_err());
}

// ---------------------------------------------------------------------------
// The computes of the automatic entry wizard.
// ---------------------------------------------------------------------------

/// The fixture lines of the automatic entry tests: two posted lines of the
/// same company and account type.
async fn automatic_entry_fixture(env: &Environment, balances: &[f64], same_account_type: bool) -> Records {
    // the currency the format helpers read
    let currency = env.model("res.currency").browse(vec![odoo_orm::identifiers::Id::Db(1)]);
    cache_value(env, &currency, "symbol", v!("$")).await;
    cache_value(env, &currency, "position", v!("before")).await;
    cache_value(env, &currency, "decimal_places", Value::Int(2)).await;
    cache_value(env, &currency, "name", v!("USD")).await;
    // the company and its root
    let company = env.model("res.company").browse(vec![odoo_orm::identifiers::Id::Db(31)]);
    cache_value(env, &company, "root_id", Value::Int(31)).await;
    cache_value(env, &company, "currency_id", Value::Int(1)).await;
    cache_value(env, &company, "parent_ids", Value::Bool(false)).await;
    cache_value(env, &company, "partner_id", Value::Bool(false)).await;
    // the partner of the lines
    let partner = env.model("res.partner").browse(vec![odoo_orm::identifiers::Id::Db(2)]);
    cache_value(env, &partner, "name", v!("Partner")).await;
    // the lines the wizard receives (their values live in the cache)
    let mut line_ids = Vec::new();
    for (index, balance) in balances.iter().enumerate() {
        let line = env.model("account.move.line").browse(vec![odoo_orm::identifiers::Id::Db(11 + index as i64)]);
        cache_value(env, &line, "balance", Value::from(*balance)).await;
        cache_value(env, &line, "reconciled", Value::Bool(false)).await;
        cache_value(env, &line, "company_id", Value::Int(31)).await;
        let account_id = if same_account_type || index == 0 { 41 } else { 42 };
        cache_value(env, &line, "account_id", Value::Int(account_id)).await;
        cache_value(env, &line, "move_id", Value::Int(21 + index as i64)).await;
        cache_value(env, &line, "partner_id", Value::Int(2)).await;
        cache_value(env, &line, "currency_id", Value::Int(1)).await;
        cache_value(env, &line, "analytic_distribution", Value::Bool(false)).await;
        line_ids.push(Value::Int(11 + index as i64));
    }
    // the moves the lines belong to
    for index in 0..balances.len() {
        let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21 + index as i64)]);
        cache_value(env, &move_, "state", v!("posted")).await;
        cache_value(env, &move_, "company_id", Value::Int(31)).await;
        cache_value(env, &move_, "name", Value::from(format!("INV/00{}", index + 1))).await;
    }
    // the accounts of the lines
    for (account_id, account_type) in [(41, "asset_fixed"), (42, "asset_current")] {
        let account = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(account_id)]);
        cache_value(env, &account, "account_type", Value::from(account_type)).await;
    }
    let wizard = new_record(env, "account.automatic.entry.wizard", vals! {}).await;
    cache_value(env, &wizard, "company_id", Value::Int(31)).await;
    cache_value(env, &wizard, "move_line_ids", Value::from_vec(line_ids)).await;
    wizard
}

/// `_compute_total_amount`, `_compute_percentage` and `_compute_account_type`
/// on the fixture balances.
#[tokio::test]
async fn test_automatic_entry_amount_computes() {
    let env = fixture("test_ae_computes", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = automatic_entry_fixture(&env, &[30.0, -50.0], true).await;
    cache_value(&env, &wizard, "percentage", Value::from(50.0)).await;

    // `total_amount = (percentage or 100) * sum(balances) / 100`
    wizard.call("_compute_total_amount", &[], &Object::new()).await.expect("compute");
    let total = cached_value(&env, &wizard, "total_amount").await;
    assert_eq!(total, Value::from(50.0 * -20.0 / 100.0));

    // `percentage = min((total_amount / total) * 100, 100)` — `total` is the
    // (truthy) balance sum, not the total amount
    wizard.call("_compute_percentage", &[], &Object::new()).await.expect("compute");
    let percentage = cached_value(&env, &wizard, "percentage").await;
    assert_eq!(percentage, Value::from(50.0));

    // `account_type = 'income' if sum(balances) < 0 else 'expense'`
    wizard.call("_compute_account_type", &[], &Object::new()).await.expect("compute");
    let account_type = cached_value(&env, &wizard, "account_type").await;
    assert_eq!(account_type, v!("income"));
}

/// `_compute_percentage` falls back on the total amount when the balance sum
/// is zero, and gives 100 when both are zero.
#[tokio::test]
async fn test_automatic_entry_percentage_fallbacks() {
    let env = fixture("test_ae_percentage_zero", vals! {"allowed_company_ids": v!([31])}).await;
    // zero balances: `total = (0.0 or total_amount)` — the total amount wins
    let wizard = automatic_entry_fixture(&env, &[0.0], true).await;
    cache_value(&env, &wizard, "percentage", Value::from(1.0)).await;
    // set the total amount through the compute (percentage or 100 = 100)
    wizard.call("_compute_total_amount", &[], &Object::new()).await.expect("compute");
    // `total = 0.0 or 0.0` — falsy → `total != 0` is False → percentage 100
    wizard.call("_compute_percentage", &[], &Object::new()).await.expect("compute");
    let percentage = cached_value(&env, &wizard, "percentage").await;
    assert_eq!(percentage, Value::from(100.0));
}

/// `_compute_journal_id` and the accrual-account computes read the company;
/// the inverses write back on it.
#[tokio::test]
async fn test_automatic_entry_company_computes_and_inverses() {
    let env = fixture("test_ae_company", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = automatic_entry_fixture(&env, &[30.0], true).await;
    let company = env.model("res.company").browse(vec![odoo_orm::identifiers::Id::Db(31)]);
    cache_value(&env, &company, "automatic_entry_default_journal_id", Value::Int(61)).await;
    cache_value(&env, &company, "expense_accrual_account_id", Value::Int(46)).await;
    cache_value(&env, &company, "revenue_accrual_account_id", Value::Int(45)).await;

    wizard.call("_compute_journal_id", &[], &Object::new()).await.expect("compute");
    assert_eq!(cached_value(&env, &wizard, "journal_id").await, Value::Int(61));
    wizard.call("_compute_expense_accrual_account", &[], &Object::new()).await.expect("compute");
    assert_eq!(cached_value(&env, &wizard, "expense_accrual_account").await, Value::Int(46));
    wizard.call("_compute_revenue_accrual_account", &[], &Object::new()).await.expect("compute");
    assert_eq!(cached_value(&env, &wizard, "revenue_accrual_account").await, Value::Int(45));

    // the inverses write back on the company
    wizard.set("journal_id", Value::Int(62)).await.expect("set");
    wizard.call("_inverse_journal_id", &[], &Object::new()).await.expect("inverse");
    assert_eq!(cached_value(&env, &company, "automatic_entry_default_journal_id").await, Value::Int(62));
}

/// `_constraint_percentage` raises on a percentage out of (0, 100] for
/// `change_period` only.
#[tokio::test]
async fn test_automatic_entry_constraint_percentage() {
    let env = fixture("test_ae_constraint", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = automatic_entry_fixture(&env, &[30.0], true).await;
    cache_value(&env, &wizard, "action", v!("change_period")).await;
    cache_value(&env, &wizard, "percentage", Value::from(150.0)).await;
    let err = wizard.call("_constraint_percentage", &[], &Object::new()).await.expect_err("constraint");
    assert_eq!(err.exception_type(), "UserError");
    // another action: no constraint
    cache_value(&env, &wizard, "action", v!("change_account")).await;
    wizard.call("_constraint_percentage", &[], &Object::new()).await.expect("no constraint");
    // a percentage in range: no constraint
    cache_value(&env, &wizard, "action", v!("change_period")).await;
    cache_value(&env, &wizard, "percentage", Value::from(100.0)).await;
    wizard.call("_constraint_percentage", &[], &Object::new()).await.expect("no constraint");
}

// ---------------------------------------------------------------------------
// `default_get` (account_automatic_entry_wizard.py:137).
// ---------------------------------------------------------------------------

/// `default_get` fills the selected lines, the root company and the action.
#[tokio::test]
async fn test_automatic_entry_default_get() {
    let env = fixture(
        "test_ae_default_get",
        vals! {"active_model": "account.move.line", "active_ids": v!([11, 12])},
    ).await;
    let wizard = automatic_entry_fixture(&env, &[30.0, 40.0], true).await;
    let fields = v!(["move_line_ids", "company_id", "action"]);
    let res = value_of(
        wizard.call("default_get", &[fields], &Object::new()).await.expect("default_get"),
        "default_get",
    );
    assert_eq!(res.get("move_line_ids").and_then(Value::as_slice).map(<[Value]>::len), Some(1));
    let command = res.get("move_line_ids").and_then(Value::as_slice).and_then(|items| items.first()).and_then(Value::as_slice).unwrap().to_vec();
    assert_eq!(command[0], v!(6));
    assert_eq!(command[1], v!(0));
    assert_eq!(
        command[2].as_slice().map(|ids| ids.to_vec()),
        Some(vec![Value::Int(11), Value::Int(12)])
    );
    // `res['company_id'] = move_line_ids[0].company_id.root_id.id`
    assert_eq!(res.get("company_id"), Some(&Value::Int(31)));
    // both actions allowed: the last one of the selection is kept
    assert_eq!(res.get("action"), Some(&v!("change_account")));
}

/// `default_get` honours the `default_action` of the context and drops
/// `change_period` when the account types differ.
#[tokio::test]
async fn test_automatic_entry_default_get_actions() {
    let env = fixture(
        "test_ae_default_get_actions",
        vals! {"active_model": "account.move.line", "active_ids": v!([11, 12])},
    ).await;
    let fields = v!(["move_line_ids", "company_id", "action"]);
    // same account types + default_action: the action is the context one
    let wizard = automatic_entry_fixture(&env, &[30.0, 40.0], true).await;
    let recs = wizard.with_context(vals! {"default_action": "change_period"});
    let res = value_of(
        recs.call("default_get", &[fields.clone()], &Object::new()).await.expect("default_get"),
        "default_get",
    );
    assert_eq!(res.get("action"), Some(&v!("change_period")));

    // different account types: `change_period` is discarded, and with
    // `default_action = 'change_period'` nothing remains
    let wizard = automatic_entry_fixture(&env, &[30.0, 40.0], false).await;
    let recs = wizard.with_context(vals! {"default_action": "change_period"});
    let err = recs
        .call("default_get", &[fields], &Object::new())
        .await
        .expect_err("no possible action");
    assert_eq!(err.exception_type(), "UserError");
}

/// `default_get` requires the journal items and posted, unreconciled lines.
#[tokio::test]
async fn test_automatic_entry_default_get_errors() {
    // another active model: "This can only be used on journal items"
    let env = fixture(
        "test_ae_default_get_wrong_model",
        vals! {"active_model": "account.move", "active_ids": v!([21])},
    ).await;
    let wizard = new_record(&env, "account.automatic.entry.wizard", vals! {}).await;
    let err = wizard
        .call("default_get", &[v!(["move_line_ids"])], &Object::new())
        .await
        .expect_err("wrong active model");
    assert_eq!(err.exception_type(), "UserError");

    // a draft move: "posted entries"
    let env = fixture(
        "test_ae_default_get_draft",
        vals! {"active_model": "account.move.line", "active_ids": v!([11])},
    ).await;
    let wizard = automatic_entry_fixture(&env, &[30.0], true).await;
    let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21)]);
    cache_value(&env, &move_, "state", v!("draft")).await;
    let err = wizard
        .call("default_get", &[v!(["move_line_ids"])], &Object::new())
        .await
        .expect_err("draft move");
    assert_eq!(err.exception_type(), "UserError");
}

// ---------------------------------------------------------------------------
// The change-period line dicts (account_automatic_entry_wizard.py:263, 322).
// ---------------------------------------------------------------------------

/// The fixture wizard of the change-period tests, with its accrual accounts
/// and the move/lines the cut-off label reads.
async fn change_period_fixture(env: &Environment) -> Records {
    let wizard = automatic_entry_fixture(env, &[100.0, 40.0], true).await;
    cache_value(env, &wizard, "percentage", Value::from(50.0)).await;
    cache_value(env, &wizard, "account_type", v!("income")).await;
    cache_value(env, &wizard, "date", date("2026-01-31")).await;
    cache_value(env, &wizard, "revenue_accrual_account", Value::Int(45)).await;
    cache_value(env, &wizard, "expense_accrual_account", Value::Int(46)).await;
    cache_value(env, &wizard, "journal_id", Value::Int(61)).await;
    cache_value(env, &wizard, "destination_account_id", Value::Int(45)).await;
    // the accrual accounts and the destination (display_name of `_format_strings`)
    let revenue = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(45)]);
    cache_value(env, &revenue, "display_name", v!("Accrual Revenue")).await;
    let destination = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(45)]);
    cache_value(env, &destination, "display_name", v!("Accrual Revenue")).await;
    // the journal (no currency of its own: the company currency is used)
    let journal = env.model("account.journal").browse(vec![odoo_orm::identifiers::Id::Db(61)]);
    cache_value(env, &journal, "company_id", Value::Int(31)).await;
    cache_value(env, &journal, "currency_id", Value::Bool(false)).await;
    // the lines' amounts
    for (index, (debit, credit, amount_currency)) in [(100.0, 0.0, 100.0), (0.0, 40.0, -40.0)].iter().enumerate() {
        let line = env.model("account.move.line").browse(vec![odoo_orm::identifiers::Id::Db(11 + index as i64)]);
        cache_value(env, &line, "debit", Value::from(*debit)).await;
        cache_value(env, &line, "credit", Value::from(*credit)).await;
        cache_value(env, &line, "amount_currency", Value::from(*amount_currency)).await;
        cache_value(env, &line, "currency_id", Value::Int(1)).await;
        cache_value(env, &line, "date", date("2026-01-15")).await;
    }
    // the moves' dates (the cut-off label and `format_date` read them)
    for index in 0..2 {
        let move_ = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(21 + index as i64)]);
        cache_value(env, &move_, "date", date("2026-01-15")).await;
    }
    wizard
}

/// `_get_move_line_dict_vals_change_period`: the two counterpart lines of one
/// item, on the new-date move and on the accrual move.
#[tokio::test]
async fn test_change_period_line_dicts() {
    let env = fixture("test_ae_line_dicts", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = change_period_fixture(&env).await;

    let commands = value_of(
        wizard
            .call("_get_move_line_dict_vals_change_period", &[Value::Int(11), v!("new_date")], &Object::new())
            .await
            .expect("line dicts"),
        "_get_move_line_dict_vals_change_period",
    );
    let commands = commands.as_slice().expect("two commands");
    assert_eq!(commands.len(), 2);
    // the first line keeps the direction of the source, the second reverses it
    let first = commands[0].as_slice().expect("command triple");
    let first_vals = first[2].as_object().expect("vals");
    assert_eq!(first_vals.get("name").and_then(Value::as_str), Some("Cut-off INV/001 50.00%"));
    assert_eq!(first_vals.get("debit"), Some(&Value::from(50.0)));
    assert_eq!(first_vals.get("credit"), Some(&Value::from(0.0)));
    assert_eq!(first_vals.get("amount_currency"), Some(&Value::from(50.0)));
    assert_eq!(first_vals.get("account_id"), Some(&Value::Int(41)));
    assert_eq!(first_vals.get("partner_id"), Some(&Value::Int(2)));
    let second = commands[1].as_slice().expect("command triple");
    let second_vals = second[2].as_object().expect("vals");
    assert_eq!(second_vals.get("debit"), Some(&Value::from(0.0)));
    assert_eq!(second_vals.get("credit"), Some(&Value::from(50.0)));
    assert_eq!(second_vals.get("amount_currency"), Some(&Value::from(-50.0)));
    // the accrual account of the 'income' wizard is the revenue one
    assert_eq!(second_vals.get("account_id"), Some(&Value::Int(45)));

    // on the accrual move the directions are swapped
    let commands = value_of(
        wizard
            .call("_get_move_line_dict_vals_change_period", &[Value::Int(11), v!("2026-01-31")], &Object::new())
            .await
            .expect("line dicts"),
        "_get_move_line_dict_vals_change_period",
    );
    let first = commands.as_slice().expect("commands")[0].as_slice().expect("triple")[2]
        .as_object()
        .expect("vals")
        .clone();
    assert_eq!(first.get("debit"), Some(&Value::from(0.0)));
    assert_eq!(first.get("credit"), Some(&Value::from(50.0)));
    assert_eq!(first.get("account_id"), Some(&Value::Int(41)));
}

/// `_get_move_dict_vals_change_period`: one move per lock-safe date plus the
/// new-date move, each carrying the two counterpart lines per item.
#[tokio::test]
async fn test_change_period_move_dicts() {
    let env = fixture("test_ae_move_dicts", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = change_period_fixture(&env).await;
    let move_vals = value_of(
        wizard.call("_get_move_dict_vals_change_period", &[], &Object::new()).await.expect("move dicts"),
        "_get_move_dict_vals_change_period",
    );
    let moves = move_vals.as_slice().expect("move dicts");
    // the new_date move first, then the groups in the order of the lines
    assert_eq!(moves.len(), 2);
    let new_date_move = moves[0].as_object().expect("vals");
    assert_eq!(new_date_move.get("date").and_then(Value::as_str), Some("2026-01-31"));
    assert_eq!(new_date_move.get("move_type").and_then(Value::as_str), Some("entry"));
    assert_eq!(new_date_move.get("journal_id"), Some(&Value::Int(61)));
    // `adjusting_entry_origin_move_ids: self.move_line_ids.move_id.ids`
    assert_eq!(
        new_date_move.get("adjusting_entry_origin_move_ids").and_then(Value::as_slice).map(<[Value]>::to_vec),
        Some(vec![Value::Int(21), Value::Int(22)])
    );
    let line_ids = new_date_move.get("line_ids").and_then(Value::as_slice).expect("lines");
    assert_eq!(line_ids.len(), 4); // two items x two counterpart lines
    // the accrual move of the group
    let accrual_move = moves[1].as_object().expect("vals");
    assert_eq!(accrual_move.get("date").and_then(Value::as_str), Some("2026-01-15"));
    assert_eq!(accrual_move.get("line_ids").and_then(Value::as_slice).map(<[Value]>::len), Some(4));
}

// ---------------------------------------------------------------------------
// The change-account move dict (account_automatic_entry_wizard.py:170).
// ---------------------------------------------------------------------------

/// `_get_move_dict_vals_change_account` on two lines: the counterpart line
/// with the prorated analytic distribution and the per-account lines.
#[tokio::test]
async fn test_change_account_move_dict() {
    let env = fixture("test_ae_change_account", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = automatic_entry_fixture(&env, &[100.0, 40.0], true).await;
    cache_value(&env, &wizard, "percentage", Value::from(50.0)).await;
    cache_value(&env, &wizard, "date", date("2026-01-31")).await;
    cache_value(&env, &wizard, "journal_id", Value::Int(61)).await;
    cache_value(&env, &wizard, "destination_account_id", Value::Int(45)).await;
    // the lines: the first carries an analytic distribution
    let line11 = env.model("account.move.line").browse(vec![odoo_orm::identifiers::Id::Db(11)]);
    cache_value(&env, &line11, "amount_currency", Value::from(100.0)).await;
    cache_value(&env, &line11, "currency_id", Value::Int(1)).await;
    cache_value(&env, &line11, "partner_id", Value::Int(2)).await;
    cache_value(&env, &line11, "date", date("2026-01-15")).await;
    cache_value(&env, &line11, "analytic_distribution", v!({"55": 50.0})).await;
    let line12 = env.model("account.move.line").browse(vec![odoo_orm::identifiers::Id::Db(12)]);
    cache_value(&env, &line12, "amount_currency", Value::from(40.0)).await;
    cache_value(&env, &line12, "currency_id", Value::Int(1)).await;
    cache_value(&env, &line12, "partner_id", Value::Int(2)).await;
    cache_value(&env, &line12, "date", date("2026-01-15")).await;
    // the destination account and its (empty) currency and companies
    let destination = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(45)]);
    cache_value(&env, &destination, "display_name", v!("Dest")).await;
    cache_value(&env, &destination, "currency_id", Value::Bool(false)).await;
    cache_value(&env, &destination, "company_ids", Value::from_vec([Value::Int(31)])).await;
    // the accounts of the lines: account 41 carries the company of the wizard
    let account41 = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(41)]);
    cache_value(&env, &account41, "display_name", v!("Account 41")).await;
    cache_value(&env, &account41, "company_ids", Value::from_vec([Value::Int(31)])).await;
    let account42 = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(42)]);
    cache_value(&env, &account42, "display_name", v!("Account 42")).await;
    cache_value(&env, &account42, "company_ids", Value::from_vec([Value::Int(31)])).await;
    let journal = env.model("account.journal").browse(vec![odoo_orm::identifiers::Id::Db(61)]);
    cache_value(&env, &journal, "company_id", Value::Int(31)).await;
    cache_value(&env, &journal, "currency_id", Value::Bool(false)).await;

    let move_vals = value_of(
        wizard.call("_get_move_dict_vals_change_account", &[], &Object::new()).await.expect("move dict"),
        "_get_move_dict_vals_change_account",
    );
    let moves = move_vals.as_slice().expect("one move");
    assert_eq!(moves.len(), 1);
    let move_vals = moves[0].as_object().expect("vals");
    assert_eq!(move_vals.get("move_type").and_then(Value::as_str), Some("entry"));
    assert_eq!(move_vals.get("name").and_then(Value::as_str), Some("/"));
    assert_eq!(move_vals.get("journal_id"), Some(&Value::Int(61)));
    assert_eq!(move_vals.get("company_id"), Some(&Value::Int(31)));
    assert_eq!(move_vals.get("date").and_then(Value::as_str), Some("2026-01-31"));
    assert_eq!(move_vals.get("ref").and_then(Value::as_str), Some("Transfer entry to Dest"));
    let lines = move_vals.get("line_ids").and_then(Value::as_slice).expect("lines");
    // the counterpart line, then one line per source account
    assert_eq!(lines.len(), 3);
    let counterpart = lines[0].as_slice().expect("triple")[2].as_object().expect("vals");
    assert_eq!(counterpart.get("name").and_then(Value::as_str), Some("Transfer counterpart"));
    assert_eq!(counterpart.get("account_id"), Some(&Value::Int(45)));
    assert_eq!(counterpart.get("partner_id"), Some(&Value::Int(2)));
    assert_eq!(counterpart.get("debit"), Some(&Value::from(140.0)));
    // `balance < 0 and round(-balance) or 0` — the falsy branch gives the int 0
    assert_eq!(counterpart.get("credit"), Some(&v!(0)));
    assert_eq!(counterpart.get("amount_currency"), Some(&Value::from(140.0)));
    assert_eq!(counterpart.get("currency_id"), Some(&Value::Int(1)));
    // the prorata of the distribution over the total balance (100 * 50 / 140)
    let distribution = counterpart.get("analytic_distribution").and_then(Value::as_object).expect("distribution");
    let share = distribution.get("55").and_then(Value::as_f64).expect("share");
    assert!((share - 100.0 * 50.0 / 140.0).abs() < 1e-9, "{share}");

    let source_line = lines[1].as_slice().expect("triple")[2].as_object().expect("vals");
    // the source account keeps the reversed direction
    assert_eq!(source_line.get("name").and_then(Value::as_str), Some("Transfer to Dest"));
    assert_eq!(source_line.get("account_id"), Some(&Value::Int(41)));
    assert_eq!(source_line.get("debit"), Some(&v!(0)));
    assert_eq!(source_line.get("credit"), Some(&Value::from(100.0)));
    assert_eq!(source_line.get("amount_currency"), Some(&Value::from(-100.0)));
    assert_eq!(source_line.get("analytic_distribution"), Some(&v!({"55": 50.0})));

    let source_line_2 = lines[2].as_slice().expect("triple")[2].as_object().expect("vals");
    // both source lines use account 41 here; they differ by their
    // analytic distribution
    assert_eq!(source_line_2.get("account_id"), Some(&Value::Int(41)));
    assert_eq!(source_line_2.get("credit"), Some(&Value::from(40.0)));
    assert_eq!(source_line_2.get("analytic_distribution"), Some(&Value::Bool(false)));
}

// ---------------------------------------------------------------------------
// The transfer logs (account_automatic_entry_wizard.py:504, 522).
// ---------------------------------------------------------------------------

/// `_format_transfer_source_log` on a balances dict that skips the
/// destination account, and `None` when there is nothing to log.
#[tokio::test]
async fn test_format_transfer_source_log() {
    let env = fixture("test_ae_source_log", vals! {"allowed_company_ids": v!([31])}).await;
    let wizard = automatic_entry_fixture(&env, &[100.0], true).await;
    cache_value(&env, &wizard, "percentage", Value::from(50.0)).await;
    cache_value(&env, &wizard, "date", date("2026-01-31")).await;
    cache_value(&env, &wizard, "destination_account_id", Value::Int(45)).await;
    let destination = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(45)]);
    cache_value(&env, &destination, "display_name", v!("Dest")).await;
    let account41 = env.model("account.account").browse(vec![odoo_orm::identifiers::Id::Db(41)]);
    cache_value(&env, &account41, "display_name", v!("Account 41")).await;
    let new_move = env.model("account.move").browse(vec![odoo_orm::identifiers::Id::Db(100)]);
    cache_value(&env, &new_move, "name", v!("MOV/2026/001")).await;
    cache_value(&env, &new_move, "date", date("2026-01-31")).await;

    // `{account_id: balance}` — the serialization of the Python dict keyed by
    // recordsets
    let mut balances = Object::new();
    balances.insert("41".to_string(), Value::from(100.0));
    let log = value_of(
        wizard
            .call("_format_transfer_source_log", &[Value::Object(balances), Value::Int(100)], &Object::new())
            .await
            .expect("log"),
        "_format_transfer_source_log",
    );
    let log = log.as_str().expect("html");
    assert!(log.contains("<li>"), "{log}");
    assert!(log.contains("Account 41"), "{log}");
    assert!(log.contains("Dest"), "{log}");
    // `formatLang` of the amount, in the company currency (the symbol and the
    // amount are joined by the non-breaking space of the currency format)
    assert!(log.contains('$'), "{log}");
    assert!(log.contains("100.00 (D)"), "{log}");

    // a destination balance only: the log is the empty `<ul>` (the
    // destination is filtered out of the items)
    let mut balances = Object::new();
    balances.insert("45".to_string(), Value::from(100.0));
    let ret = value_of(
        wizard
            .call("_format_transfer_source_log", &[Value::Object(balances), Value::Int(100)], &Object::new())
            .await
            .expect("log"),
        "_format_transfer_source_log",
    );
    assert_eq!(ret, v!("<ul></ul>"));

    // an empty balances dict: `None`
    let ret = wizard
        .call("_format_transfer_source_log", &[Value::Object(Object::new()), Value::Int(100)], &Object::new())
        .await
        .expect("log");
    assert!(matches!(ret, Ret::None));
}

