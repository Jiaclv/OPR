//! Tests of the wizard ported by unit account-wiz-account_move_send_wizard.
//!
//! `odoo/addons/account/tests/test_account_move_send.py` is a transactional
//! suite: every case needs PostgreSQL, so none of them can run here. The
//! expectations below come from the Python source itself: the checkbox dicts
//! `_compute_sending_method_checkboxes` builds, the selected-checkbox list
//! `_get_selected_checkboxes` returns, the settings dict `_get_sending_settings`
//! collects, the actions `open_template_creation_wizard` /
//! `_action_download` / `action_send_and_print` return and the defaults
//! `default_get` fills. The helpers the wizard inherits from
//! `account.move.send` (`_get_default_*`, `_is_applicable_*`, ...) are
//! stand-ins registered on the fixture, like Python inherits them through
//! `_inherit = ['account.move.send', 'mail.composer.mixin']`.

use std::sync::Arc;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldArgs, FieldDef};
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;

use super::computes::default_get;
use super::AccountMoveSendWizard;

// ---------------------------------------------------------------------------
// The stand-ins of the `account.move.send` helpers (base implementation
// results, with the values the tests drive).
// ---------------------------------------------------------------------------

/// Consume every argument (the stand-ins accept whatever the wizard passes).
fn accept_all(args: &[Value], kwargs: &Object) -> OdooResult<()> {
    let mut p = Params::new(args, kwargs);
    let (_rest_args, _rest_kwargs) = p.remaining();
    p.done()
}

method! {
    /// The stand-in of `BaseModel.default_get`: no defaults in the fixture
    /// (the base implementation only fills fields having a default).
    pub async fn base_default_get(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

method! {
    /// `_get_default_sending_methods` (account_move_send.py:28): the partner
    /// preferred method, `email` here.
    pub async fn default_sending_methods(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!(["email"])))
    }
}

method! {
    /// `_is_applicable_to_company` (account_move_send.py:398): always true,
    /// like the base implementation.
    pub async fn applicable_to_company(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_is_applicable_to_move` (account_move_send.py:403): the base rule —
    /// `bool(move_data['mail_partner_ids'])` when the settings carry it.
    pub async fn applicable_to_move(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        if let Some(partners) = kwargs.get("mail_partner_ids") {
            return Ok(Ret::Value(Value::Bool(partners.is_truthy())));
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_get_default_sending_settings` (account_move_send.py:70): reduced to
    /// the entries the checkbox compute reads.
    pub async fn default_sending_settings(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!({"sending_methods": v!(["email"]), "mail_partner_ids": v!([11])})))
    }
}

method! {
    /// `_get_default_invoice_edi_format` (account_move_send.py:46).
    pub async fn default_invoice_edi_format(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!("facturx")))
    }
}

method! {
    /// `_get_default_pdf_report_id` (account_move_send.py:51): the report 3.
    pub async fn default_pdf_report_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Records(recs.model("ir.actions.report").browse(vec![Id::Db(3)])))
    }
}

method! {
    /// `_get_default_mail_template_id` (account_move_send.py:66): the template 5.
    pub async fn default_mail_template_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Records(recs.model("mail.template").browse(vec![Id::Db(5)])))
    }
}

method! {
    /// `_get_alerts` (account_move_send.py:122): no alerts in the fixture.
    pub async fn get_alerts(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_check_move_constraints` (account_move_send.py:343): no constraint in
    /// the fixture.
    pub async fn check_move_constraints(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::None)
    }
}

method! {
    /// `_display_attachments_widget` (account_move_send.py:390): the base
    /// rule — `'email' in sending_methods`.
    pub async fn display_attachments_widget(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        let sending_methods = kwargs.get("sending_methods").cloned().unwrap_or(Value::Bool(false));
        let has_email = sending_methods.as_slice().unwrap_or(&[]).iter().any(|method| method.as_str() == Some("email"));
        Ok(Ret::Value(Value::Bool(has_email)))
    }
}

method! {
    /// `_get_all_extra_edis` (account_move_send.py:33): none in base account.
    pub async fn get_all_extra_edis(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_get_default_extra_edis` (account_move_send.py:40): none in base account.
    pub async fn default_extra_edis(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_get_default_mail_partner_ids` (account_move_send.py:204): the
    /// partners 21 and 22.
    pub async fn default_mail_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Records(recs.model("res.partner").browse(vec![Id::Db(21), Id::Db(22)])))
    }
}

method! {
    /// `_get_default_mail_lang` (account_move_send.py:181).
    pub async fn default_mail_lang(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!("en_US")))
    }
}

method! {
    /// `_get_default_mail_subject` (account_move_send.py:195).
    pub async fn default_mail_subject(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!("Invoice Subject")))
    }
}

method! {
    /// `_get_default_mail_body` (account_move_send.py:185).
    pub async fn default_mail_body(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!("<p>Invoice Body</p>")))
    }
}

method! {
    /// `_get_default_mail_attachments_widget` (account_move_send.py:240): one
    /// non-manual entry in the fixture.
    pub async fn default_mail_attachments_widget(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!([v!({"name": "invoice.pdf", "manual": false})])))
    }
}

method! {
    /// `_generate_and_send_invoices` (account_move_send.py:861): returns no
    /// attachment (the sending went through).
    pub async fn generate_and_send_invoices_empty(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Records(recs.model("ir.attachment").browse(())))
    }
}

method! {
    /// `_generate_and_send_invoices` (account_move_send.py:861): returns the
    /// attachment 9 (the manual sending case).
    pub async fn generate_and_send_invoices_manual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Records(recs.model("ir.attachment").browse(vec![Id::Db(9)])))
    }
}

// The stand-ins on the other models the wizard calls.

method! {
    /// `account.move._get_available_action_reports`: the reports 3 and 4.
    pub async fn available_action_reports(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Records(recs.model("ir.actions.report").browse(vec![Id::Db(3), Id::Db(4)])))
    }
}

method! {
    /// `res.lang._get_data(code=...)`: the asked code.
    pub async fn lang_get_data(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: String = p.opt("code")?.ok_or_else(|| OdooError::internal("_get_data() missing 'code'"))?;
        p.done()?;
        Ok(Ret::Value(v!({"id": 1, "code": code})))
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
    /// `ir.default._get_model_defaults(model)`: no company default in the fixture.
    pub async fn ir_default_get_model_defaults(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

method! {
    /// `ir.model.fields.get_field_selection('res.partner', 'invoice_sending_method')`:
    /// the selection of account/models/partner.py:638-645.
    pub async fn get_field_selection(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.opt("model")?.ok_or_else(|| OdooError::internal("get_field_selection() missing 'model'"))?;
        let field: String = p.opt("field")?.ok_or_else(|| OdooError::internal("get_field_selection() missing 'field'"))?;
        p.done()?;
        assert_eq!((model.as_str(), field.as_str()), ("res.partner", "invoice_sending_method"));
        Ok(Ret::Value(Value::from_vec(vec![
            Value::Tuple(vec![v!("manual"), v!("Manual")]),
            Value::Tuple(vec![v!("email"), v!("by Email")]),
        ])))
    }
}

// ---------------------------------------------------------------------------
// The no-database fixture.
// ---------------------------------------------------------------------------

/// Add a field to a class, the way the registry setup would resolve it.
fn add_field(class: &mut ModelClass, field: FieldDef) {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(class.name.as_str(), &name);
    class.fields.insert(name, field);
}

/// Register one method on a class.
fn add_method(class: &mut ModelClass, method: Method) {
    let chain = Arc::new(MethodChain::from_methods(vec![method]));
    class.methods.insert(chain.get(0).expect("non-empty chain").name.to_string(), chain);
}

/// The log-access fields every model carries (`_log_access = True`).
fn log_access_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::many2one("create_uid", "res.users"),
        FieldDef::datetime("create_date"),
        FieldDef::many2one("write_uid", "res.users"),
        FieldDef::datetime("write_date"),
    ]
}

/// A minimal model class: the `id` field plus the given ones and methods.
fn simple_class(name: &str, fields: Vec<FieldDef>, methods: Vec<Method>) -> ModelClass {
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
    class
}

/// The `account.move.send.wizard` fixture: the wizard class (its fields, the
/// unit methods and the `account.move.send` stand-ins) on a registry holding
/// the comodels the wizard reads.
fn wizard_fixture(name: &str, context: Object, send_attachments: bool) -> (Environment, Arc<ModelClass>) {
    let mut wizard_class = ModelClass::new("account.move.send.wizard", ModelMeta::new("account.move.send.wizard"));
    add_field(&mut wizard_class, FieldDef::id());
    for field in log_access_fields() {
        add_field(&mut wizard_class, field);
    }
    // the mail.composer.mixin fields the wizard uses (Python inherits them
    // through `_inherit = ['mail.composer.mixin']`)
    add_field(&mut wizard_class, FieldDef::char("subject").store(true).readonly(false).compute("_compute_subject"));
    add_field(&mut wizard_class, FieldDef::html("body").store(true).readonly(false).compute("_compute_body"));
    add_field(&mut wizard_class, FieldDef::boolean("can_edit_body").compute("_compute_can_edit_body"));
    add_field(&mut wizard_class, FieldDef::char("render_model").compute("_compute_render_model"));
    for field in AccountMoveSendWizard.fields() {
        add_field(&mut wizard_class, field);
    }
    // the base methods of the ORM (the registry prepends them to every
    // model's chain; `check_access` passes in superuser mode)
    for method in odoo_orm::models::base_model_methods() {
        add_method(&mut wizard_class, method);
    }
    // the unit methods, like `defs()` registers them
    let methods = AccountMoveSendWizard.methods();
    for method in methods {
        add_method(&mut wizard_class, method);
    }
    // the `account.move.send` stand-ins (Python inherits them through _inherit)
    for method in [
        Method::new("_get_default_sending_methods", default_sending_methods),
        Method::new("_is_applicable_to_company", applicable_to_company),
        Method::new("_is_applicable_to_move", applicable_to_move),
        Method::new("_get_default_sending_settings", default_sending_settings),
        Method::new("_get_default_invoice_edi_format", default_invoice_edi_format),
        Method::new("_get_default_pdf_report_id", default_pdf_report_id),
        Method::new("_get_default_mail_template_id", default_mail_template_id),
        Method::new("_get_alerts", get_alerts),
        Method::new("_check_move_constraints", check_move_constraints),
        Method::new("_display_attachments_widget", display_attachments_widget),
        Method::new("_get_all_extra_edis", get_all_extra_edis),
        Method::new("_get_default_extra_edis", default_extra_edis),
        Method::new("_get_default_mail_partner_ids", default_mail_partner_ids),
        Method::new("_get_default_mail_lang", default_mail_lang),
        Method::new("_get_default_mail_subject", default_mail_subject),
        Method::new("_get_default_mail_body", default_mail_body),
        Method::new("_get_default_mail_attachments_widget", default_mail_attachments_widget),
        Method::new(
            "_generate_and_send_invoices",
            if send_attachments { generate_and_send_invoices_manual } else { generate_and_send_invoices_empty },
        ),
    ] {
        add_method(&mut wizard_class, method);
    }
    // the relation of `mail_partner_ids`, the way `many2many_setup_relation`
    // computes it at registry setup (the tables in alphabetical order)
    if let FieldArgs::Many2many { relation, column1, column2, .. } =
        &mut wizard_class.fields.get_mut("mail_partner_ids").expect("mail_partner_ids").args
    {
        *relation = Some("account_move_send_wizard_res_partner_rel".to_string());
        *column1 = Some("account_move_send_wizard_id".to_string());
        *column2 = Some("res_partner_id".to_string());
    }
    // the default_get chain: the unit implementation first (most-derived),
    // then the base stand-in
    let chain = vec![Method::new("default_get", default_get), Method::new("default_get", base_default_get)];
    wizard_class
        .methods
        .insert("default_get".to_string(), Arc::new(MethodChain::from_methods(chain)));

    let mut registry = Registry::init(name, Vec::new());
    registry.set_model("account.move.send.wizard", Arc::new(wizard_class));

    // account.move, with the fields the wizard reads on the move
    registry.set_model(
        "account.move",
        Arc::new(simple_class(
            "account.move",
            vec![
                FieldDef::many2one("company_id", "res.company"),
                FieldDef::many2one("partner_id", "res.partner"),
                FieldDef::many2one("commercial_partner_id", "res.partner"),
                FieldDef::many2one("invoice_pdf_report_id", "ir.actions.report"),
            ],
            vec![Method::new("_get_available_action_reports", available_action_reports)],
        )),
    );
    // res.partner, with the fields the wizard reads on the partners and the
    // `invoice_edi_format` selection the lambda reads (`[]`, "to extend")
    registry.set_model(
        "res.partner",
        Arc::new(simple_class(
            "res.partner",
            vec![
                FieldDef::char("email"),
                FieldDef::many2one("invoice_template_pdf_report_id", "ir.actions.report"),
                odoo_orm::fields::FieldDef::selection("invoice_edi_format", odoo_orm::fields::SelectionSpec::Static(vec![])),
            ],
            Vec::new(),
        )),
    );
    // res.users, with the partner the settings dict reads
    registry.set_model(
        "res.users",
        Arc::new(simple_class("res.users", vec![FieldDef::many2one("partner_id", "res.partner")], Vec::new())),
    );
    // the remaining comodels: id-only classes plus the fakes
    registry.set_model("res.company", Arc::new(simple_class("res.company", Vec::new(), Vec::new())));
    registry.set_model("ir.actions.report", Arc::new(simple_class("ir.actions.report", Vec::new(), Vec::new())));
    registry.set_model("mail.template", Arc::new(simple_class("mail.template", Vec::new(), Vec::new())));
    registry.set_model("ir.attachment", Arc::new(simple_class("ir.attachment", Vec::new(), Vec::new())));
    registry.set_model(
        "res.lang",
        Arc::new(simple_class("res.lang", Vec::new(), vec![
            Method::new("_get_data", lang_get_data),
            Method::new("_lang_get", lang_get),
        ])),
    );
    registry.set_model(
        "ir.model.fields",
        Arc::new(simple_class("ir.model.fields", Vec::new(), vec![Method::new("get_field_selection", get_field_selection)])),
    );
    // ir.default: the model defaults of the base addon (an empty dict, so
    // `default_get` only sees the context and the field defaults — the way
    // the odoo-orm fixtures register it)
    let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    add_field(&mut ir_default, FieldDef::id());
    add_method(&mut ir_default, Method::new("_get_model_defaults", ir_default_get_model_defaults));
    registry.set_model("ir.default", Arc::new(ir_default));

    let env = Environment::new(Cursor::null(name), SUPERUSER_ID, context, true, Arc::new(registry))
        .expect("fixture environment");
    let class = env.registry().get_model("account.move.send.wizard").expect("wizard class");
    (env, class)
}

/// A wizard record with cached values, on a database id (a transient record
/// the form would have created; the values live in the cache of the
/// environment, the way a read of stored values would leave them).
async fn wizard_record(env: &Environment, class: &Arc<ModelClass>, values: Object) -> Records {
    wizard_record_at(env, class, 1, values).await
}

/// [`wizard_record`] on an explicit record id, for the fixtures holding
/// several wizard records.
async fn wizard_record_at(env: &Environment, class: &Arc<ModelClass>, id: i64, values: Object) -> Records {
    let recs = Records::new(env.clone(), Arc::clone(class), vec![Id::Db(id)]);
    for (name, value) in &values {
        cache_value(env, &recs, name, value.clone()).await;
    }
    recs
}

/// Cache ``value`` for ``field`` on ``recs``, the way a fetch of stored values
/// would.
async fn cache_value(env: &Environment, recs: &Records, field_name: &str, value: Value) {
    let field = env
        .registry()
        .get_model(recs.model_name())
        .expect("model class")
        .get_field(field_name)
        .expect("field")
        .clone();
    env.cache().set(recs, &field, value, false).await.expect("cache set");
}

/// Cache the `partner_id` of the environment user (`author_partner_id` of
/// `_get_sending_settings`).
async fn cache_user_partner(env: &Environment) {
    let users = env.model("res.users").browse(vec![Id::Db(env.uid())]);
    cache_value(env, &users, "partner_id", Value::Int(2)).await;
}

/// The default wizard record of the fixtures: the move 7.
async fn wizard_of_move(env: &Environment, class: &Arc<ModelClass>) -> Records {
    let wizard = wizard_record(env, class, vals! {"move_id": v!(7)}).await;
    // the fields of the move the computes read (no database is involved)
    let mv = wizard.recs("move_id").await.expect("move");
    cache_value(env, &mv, "company_id", Value::Int(8)).await;
    cache_value(env, &mv, "partner_id", Value::Int(2)).await;
    cache_value(env, &mv, "commercial_partner_id", Value::Int(2)).await;
    cache_value(env, &mv, "invoice_pdf_report_id", Value::Bool(false)).await;
    let partner = env.model("res.partner").browse(vec![Id::Db(2)]);
    cache_value(env, &partner, "invoice_template_pdf_report_id", Value::Bool(false)).await;
    wizard
}

/// Cache the given values on ``recs``.
async fn cache_values(env: &Environment, recs: &Records, values: Object) {
    for (name, value) in &values {
        cache_value(env, recs, name, value.clone()).await;
    }
}

/// Call a method of the fixture by name, like the RPC layer or a sibling unit
/// would.
async fn call(recs: &Records, method_name: &str, args: &[Value]) -> OdooResult<Ret> {
    recs.call(method_name, args, &Object::new()).await
}

/// The value of a call result known to carry one.
fn value_of(ret: Ret, what: &str) -> Value {
    match ret {
        Ret::Value(value) => value,
        _ => panic!("{what} did not return a value: {ret:?}"),
    }
}

// ---------------------------------------------------------------------------
// `default_get` (account_move_send_wizard.py:95).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_default_get_moves_in_the_active_move() {
    let (env, class) = wizard_fixture(
        "test_amsend_default_get",
        vals! {"active_model": "account.move", "active_ids": v!([7])},
        false,
    );
    let wizard = wizard_record(&env, &class, Object::new()).await;
    let ret = call(&wizard, "default_get", &[v!(["move_id", "template_name"])]).await.unwrap();
    let results = value_of(ret, "default_get");
    // `move_id` comes from `active_ids`, `template_name` has no default
    assert_eq!(results.get("move_id"), Some(&v!(7)), "{results}");
    assert_eq!(results.get("template_name"), None, "{results}");
}

#[tokio::test]
async fn test_default_get_needs_active_ids() {
    let (env, class) = wizard_fixture("test_amsend_default_get_no_ids", Object::new(), false);
    let wizard = wizard_record(&env, &class, Object::new()).await;
    // Python: `self.env.context.get('active_ids', [])[0]` on an empty list
    let err = call(&wizard, "default_get", &[v!(["move_id"])]).await.unwrap_err();
    assert!(err.to_string().contains("IndexError"), "{err}");
}

#[tokio::test]
async fn test_default_get_only_fills_move_id() {
    let (env, class) = wizard_fixture(
        "test_amsend_default_get_other_fields",
        vals! {"active_ids": v!([7])},
        false,
    );
    let wizard = wizard_record(&env, &class, Object::new()).await;
    // `move_id` not requested: the super result is returned untouched
    let ret = call(&wizard, "default_get", &[v!(["template_name"])]).await.unwrap();
    assert_eq!(value_of(ret, "default_get"), v!({}));
}

// ---------------------------------------------------------------------------
// `_get_selected_checkboxes` (account_move_send_wizard.py:346) and the
// `_compute_sending_methods` / `_inverse_sending_methods` pair.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_selected_checkboxes() {
    let (env, class) = wizard_fixture("test_amsend_selected", Object::new(), false);
    let wizard = wizard_record(&env, &class, Object::new()).await;
    let checkboxes = v!({"email": v!({"checked": true, "label": "by Email"}), "post": v!({"checked": false, "label": "By Post"})});
    let selected = value_of(call(&wizard, "_get_selected_checkboxes", &[checkboxes]).await.unwrap(), "selected");
    assert_eq!(selected, v!(["email"]));
    // a falsy argument gives the empty dict, like Python
    let selected = value_of(call(&wizard, "_get_selected_checkboxes", &[v!({})]).await.unwrap(), "selected");
    assert_eq!(selected, v!({}));
    let selected = value_of(call(&wizard, "_get_selected_checkboxes", &[v!(false)]).await.unwrap(), "selected");
    assert_eq!(selected, v!({}));
}

#[tokio::test]
async fn test_compute_sending_methods_roundtrip() {
    let (env, class) = wizard_fixture("test_amsend_sending_methods", Object::new(), false);
    let wizard = wizard_record(
        &env,
        &class,
        vals! {"sending_method_checkboxes": v!({"email": v!({"checked": true, "label": "by Email"})})},
    )
    .await;
    call(&wizard, "_compute_sending_methods", &[]).await.unwrap();
    assert_eq!(wizard.get("sending_methods").await.unwrap(), v!(["email"]));

    // the inverse rebuilds the checkboxes from the selected methods
    call(&wizard, "_inverse_sending_methods", &[]).await.unwrap();
    assert_eq!(
        wizard.get("sending_method_checkboxes").await.unwrap(),
        v!({"email": v!({"checked": true})}),
    );
}

// ---------------------------------------------------------------------------
// `_compute_sending_method_checkboxes` (account_move_send_wizard.py:130).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_sending_method_checkboxes() {
    let (env, class) = wizard_fixture("test_amsend_checkboxes", Object::new(), false);
    let wizard = wizard_of_move(&env, &class).await;
    call(&wizard, "_compute_sending_method_checkboxes", &[]).await.unwrap();
    // the `manual` method is never displayed; `email` is preferred and always
    // applicable in single mode
    assert_eq!(
        wizard.get("sending_method_checkboxes").await.unwrap(),
        v!({"email": v!({"checked": true, "label": "by Email"})}),
    );
}

// ---------------------------------------------------------------------------
// `_compute_alerts` / `_compute_extra_edis` / `_inverse_extra_edis` /
// `_compute_extra_edi_checkboxes` (account_move_send_wizard.py:108, 163-179).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_alerts() {
    let (env, class) = wizard_fixture("test_amsend_alerts", Object::new(), false);
    let wizard = wizard_record(
        &env,
        &class,
        vals! {
            "move_id": v!(7),
            "sending_methods": v!(["email"]),
            "extra_edis": v!([]),
            "mail_partner_ids": v!([11]),
        },
    )
    .await;
    call(&wizard, "_compute_alerts", &[]).await.unwrap();
    // the fixture's `_get_alerts` finds no alert (a falsy Json reads back
    // `False`, like Python's falsy `{}`)
    assert_eq!(wizard.get("alerts").await.unwrap(), v!(false));
}

#[tokio::test]
async fn test_compute_extra_edis_roundtrip() {
    let (env, class) = wizard_fixture("test_amsend_extra_edis", Object::new(), false);
    let wizard = wizard_record(
        &env,
        &class,
        vals! {"extra_edi_checkboxes": v!({"facturx": v!({"checked": true, "label": "Factur-X"})})},
    )
    .await;
    call(&wizard, "_compute_extra_edis", &[]).await.unwrap();
    assert_eq!(wizard.get("extra_edis").await.unwrap(), v!(["facturx"]));

    call(&wizard, "_inverse_extra_edis", &[]).await.unwrap();
    assert_eq!(wizard.get("extra_edi_checkboxes").await.unwrap(), v!({"facturx": v!({"checked": true})}));
}

#[tokio::test]
async fn test_compute_extra_edi_checkboxes() {
    let (env, class) = wizard_fixture("test_amsend_extra_edi_checkboxes", Object::new(), false);
    let wizard = wizard_of_move(&env, &class).await;
    call(&wizard, "_compute_extra_edi_checkboxes", &[]).await.unwrap();
    // base account registers no extra EDI (a falsy Json reads back `False`)
    assert_eq!(wizard.get("extra_edi_checkboxes").await.unwrap(), v!(false));
}

// ---------------------------------------------------------------------------
// The pdf report / template / lang / partners computes
// (account_move_send_wizard.py:155-252).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_display_attachments_widget() {
    let (env, class) = wizard_fixture("test_amsend_display_widget", Object::new(), false);
    let wizard = wizard_record(
        &env,
        &class,
        vals! {"move_id": v!(7), "sending_methods": v!(["email"]), "extra_edis": v!([])},
    )
    .await;
    call(&wizard, "_compute_display_attachments_widget", &[]).await.unwrap();
    assert_eq!(wizard.get("display_attachments_widget").await.unwrap(), v!(true));

    // without the email sending method the widget is not displayed
    let wizard = wizard_record(
        &env,
        &class,
        vals! {"move_id": v!(7), "sending_methods": v!(["manual"]), "extra_edis": v!([])},
    )
    .await;
    call(&wizard, "_compute_display_attachments_widget", &[]).await.unwrap();
    assert_eq!(wizard.get("display_attachments_widget").await.unwrap(), v!(false));
}

#[tokio::test]
async fn test_compute_invoice_edi_format() {
    let (env, class) = wizard_fixture("test_amsend_edi_format", Object::new(), false);
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "sending_methods": v!(["email"])}).await;
    call(&wizard, "_compute_invoice_edi_format", &[]).await.unwrap();
    assert_eq!(wizard.get("invoice_edi_format").await.unwrap(), v!("facturx"));
}

#[tokio::test]
async fn test_compute_pdf_report_id() {
    let (env, class) = wizard_fixture("test_amsend_pdf_report", Object::new(), false);
    let wizard = wizard_of_move(&env, &class).await;
    call(&wizard, "_compute_pdf_report_id", &[]).await.unwrap();
    assert_eq!(wizard.get("pdf_report_id").await.unwrap(), v!(3));
}

/// `_compute_available_pdf_report_ids` assigns a non-stored one2many; the
/// port's `one2many_write_batch` still requires the inverse field (Python
/// only needs it on stored fields, fields_relational.py:1052 vs the port's
/// unconditional lookup in fields_relational.rs) — ignored until the orm
/// write branch lands.
#[ignore = "TODO(port): fields_relational.rs one2many_write_batch needs the non-stored branch of fields_relational.py:1052 (unit orm-crud)"]
#[tokio::test]
async fn test_compute_available_pdf_report_ids() {
    let (env, class) = wizard_fixture("test_amsend_available_reports", Object::new(), false);
    let wizard = wizard_of_move(&env, &class).await;
    call(&wizard, "_compute_available_pdf_report_ids", &[]).await.unwrap();
    assert_eq!(wizard.get("available_pdf_report_ids").await.unwrap(), v!([3, 4]));
}

#[tokio::test]
async fn test_compute_display_pdf_report_id() {
    let (env, class) = wizard_fixture("test_amsend_display_pdf_report", Object::new(), false);
    // more than one template available and no template on the move: shown
    let wizard = wizard_of_move(&env, &class).await;
    cache_value(&env, &wizard, "available_pdf_report_ids", Value::from_vec(vec![Value::Int(3), Value::Int(4)])).await;
    call(&wizard, "_compute_display_pdf_report_id", &[]).await.unwrap();
    assert_eq!(wizard.get("display_pdf_report_id").await.unwrap(), v!(true));

    // a template on the move hides the selection
    let wizard = wizard_record_at(&env, &class, 2, vals! {"move_id": v!(7)}).await;
    cache_value(&env, &wizard, "available_pdf_report_ids", Value::from_vec(vec![Value::Int(3), Value::Int(4)])).await;
    let mv = wizard.recs("move_id").await.expect("move");
    cache_value(&env, &mv, "invoice_pdf_report_id", Value::Int(3)).await;
    call(&wizard, "_compute_display_pdf_report_id", &[]).await.unwrap();
    assert_eq!(wizard.get("display_pdf_report_id").await.unwrap(), v!(false));
}

#[tokio::test]
async fn test_compute_template_id() {
    let (env, class) = wizard_fixture("test_amsend_template", Object::new(), false);
    let wizard = wizard_of_move(&env, &class).await;
    call(&wizard, "_compute_template_id", &[]).await.unwrap();
    assert_eq!(wizard.get("template_id").await.unwrap(), v!(5));
}

#[tokio::test]
async fn test_compute_lang_without_template() {
    let (env, class) = wizard_fixture("test_amsend_lang", vals! {"lang": "fr_FR"}, false);
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "template_id": v!(false)}).await;
    call(&wizard, "_compute_lang", &[]).await.unwrap();
    // `get_lang(self.env).code` — the context language
    assert_eq!(wizard.get("lang").await.unwrap(), v!("fr_FR"));
}

#[tokio::test]
async fn test_compute_lang_with_template() {
    let (env, class) = wizard_fixture("test_amsend_lang_template", vals! {"lang": "fr_FR"}, false);
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "template_id": v!(5)}).await;
    call(&wizard, "_compute_lang", &[]).await.unwrap();
    // `_get_default_mail_lang(move, template)` — the template language
    assert_eq!(wizard.get("lang").await.unwrap(), v!("en_US"));
}

#[tokio::test]
async fn test_compute_mail_partners() {
    let (env, class) = wizard_fixture("test_amsend_mail_partners", Object::new(), false);
    // the commercial partner has an email: it is the default recipient
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "template_id": v!(false), "lang": v!("en_US")}).await;
    let mv = wizard.recs("move_id").await.expect("move");
    cache_value(&env, &mv, "commercial_partner_id", Value::Int(2)).await;
    let partner = env.model("res.partner").browse(vec![Id::Db(2)]);
    cache_value(&env, &partner, "email", Value::from("partner@example.com")).await;
    call(&wizard, "_compute_mail_partners", &[]).await.unwrap();
    assert_eq!(wizard.get("mail_partner_ids").await.unwrap(), v!([2]));

    // with a template, the template recipients take over
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "template_id": v!(5), "lang": v!("en_US")}).await;
    let mv = wizard.recs("move_id").await.expect("move");
    cache_value(&env, &mv, "commercial_partner_id", Value::Int(2)).await;
    let partner = env.model("res.partner").browse(vec![Id::Db(2)]);
    cache_value(&env, &partner, "email", Value::from("partner@example.com")).await;
    call(&wizard, "_compute_mail_partners", &[]).await.unwrap();
    assert_eq!(wizard.get("mail_partner_ids").await.unwrap(), v!([21, 22]));

    // without an email on the partner, no default recipient
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "template_id": v!(false), "lang": v!("en_US")}).await;
    let mv = wizard.recs("move_id").await.expect("move");
    cache_value(&env, &mv, "commercial_partner_id", Value::Int(2)).await;
    let partner = env.model("res.partner").browse(vec![Id::Db(2)]);
    cache_value(&env, &partner, "email", v!(false)).await;
    call(&wizard, "_compute_mail_partners", &[]).await.unwrap();
    // an empty many2many reads back as the empty list
    assert_eq!(wizard.get("mail_partner_ids").await.unwrap(), v!([]));
}

#[tokio::test]
async fn test_compute_subject_and_body() {
    let (env, class) = wizard_fixture("test_amsend_subject", Object::new(), false);
    // without a template the subject and the body stay empty
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "template_id": v!(false), "lang": v!("en_US")}).await;
    call(&wizard, "_compute_subject", &[]).await.unwrap();
    call(&wizard, "_compute_body", &[]).await.unwrap();
    eprintln!("DEBUG subject={:?}", wizard.get("subject").await);
    // Python: `wizard.subject = None` — an unset Char reads back `False`
    assert_eq!(wizard.get("subject").await.unwrap(), v!(false));
    assert_eq!(wizard.get("body").await.unwrap(), v!(false));

    // with a template, the rendered values take over
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "template_id": v!(5), "lang": v!("en_US")}).await;
    call(&wizard, "_compute_subject", &[]).await.unwrap();
    call(&wizard, "_compute_body", &[]).await.unwrap();
    assert_eq!(wizard.get("subject").await.unwrap(), v!("Invoice Subject"));
    assert_eq!(wizard.get("body").await.unwrap(), v!("<p>Invoice Body</p>"));
}

#[tokio::test]
async fn test_compute_mail_attachments_widget_keeps_manual_entries() {
    let (env, class) = wizard_fixture("test_amsend_attachments_widget", Object::new(), false);
    let wizard = wizard_record(
        &env,
        &class,
        vals! {
            "move_id": v!(7),
            "template_id": v!(5),
            "lang": v!("en_US"),
            "sending_methods": v!(["email"]),
            "extra_edis": v!([]),
            "pdf_report_id": v!(3),
            "mail_attachments_widget": v!([v!({"name": "signed.pdf", "manual": true})]),
        },
    )
    .await;
    call(&wizard, "_compute_mail_attachments_widget", &[]).await.unwrap();
    // the default entries plus the manual ones
    assert_eq!(
        wizard.get("mail_attachments_widget").await.unwrap(),
        v!([
            v!({"name": "invoice.pdf", "manual": false}),
            v!({"name": "signed.pdf", "manual": true}),
        ]),
    );
}

// ---------------------------------------------------------------------------
// The mail.compose.message-like computes
// (account_move_send_wizard.py:256-277, 328).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_res_ids() {
    let (env, class) = wizard_fixture("test_amsend_res_ids", Object::new(), false);
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7)}).await;
    call(&wizard, "_compute_res_ids", &[]).await.unwrap();
    // a Text field stores the stringified list of ids
    assert_eq!(wizard.get("res_ids").await.unwrap(), v!("[7]"));
}

#[tokio::test]
async fn test_compute_model() {
    let (env, class) = wizard_fixture("test_amsend_model", vals! {"active_model": "account.move"}, false);
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "model": v!(false)}).await;
    call(&wizard, "_compute_model", &[]).await.unwrap();
    assert_eq!(wizard.get("model").await.unwrap(), v!("account.move"));

    // an already-set model is kept
    let wizard = wizard_record_at(&env, &class, 2, vals! {"move_id": v!(7), "model": v!("res.partner")}).await;
    call(&wizard, "_compute_model", &[]).await.unwrap();
    assert_eq!(wizard.get("model").await.unwrap(), v!("res.partner"));
}

#[tokio::test]
async fn test_compute_can_edit_body() {
    let (env, class) = wizard_fixture("test_amsend_can_edit_body", Object::new(), false);
    // email selected: the body is editable
    let wizard = wizard_record(
        &env,
        &class,
        vals! {"sending_method_checkboxes": v!({"email": v!({"checked": true, "label": "by Email"})})},
    )
    .await;
    call(&wizard, "_compute_can_edit_body", &[]).await.unwrap();
    assert_eq!(wizard.get("can_edit_body").await.unwrap(), v!(true));

    // another sending method: not editable (a separate record: `sending_methods`
    // would stay cached otherwise)
    let wizard = wizard_record_at(
        &env,
        &class,
        2,
        vals! {"sending_method_checkboxes": v!({"manual": v!({"checked": true, "label": "Manual"})})},
    )
    .await;
    call(&wizard, "_compute_can_edit_body", &[]).await.unwrap();
    assert_eq!(wizard.get("can_edit_body").await.unwrap(), v!(false));
}

#[tokio::test]
async fn test_compute_render_model() {
    let (env, class) = wizard_fixture("test_amsend_render_model", Object::new(), false);
    let wizard = wizard_record(&env, &class, Object::new()).await;
    call(&wizard, "_compute_render_model", &[]).await.unwrap();
    assert_eq!(wizard.get("render_model").await.unwrap(), v!("account.move"));
}

#[tokio::test]
async fn test_compute_attachments_not_supported() {
    let (env, class) = wizard_fixture("test_amsend_attachments_not_supported", Object::new(), false);
    let wizard = wizard_record(&env, &class, Object::new()).await;
    call(&wizard, "_compute_attachments_not_supported", &[]).await.unwrap();
    // the falsy Json reads back `False`
    assert_eq!(wizard.get("attachments_not_supported").await.unwrap(), v!(false));
}

// ---------------------------------------------------------------------------
// `_check_move_id_constraints` (account_move_send_wizard.py:337) and the
// selection lambda (account_move_send_wizard.py:43).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_check_move_id_constraints() {
    let (env, class) = wizard_fixture("test_amsend_check_constraints", Object::new(), false);
    let wizard = wizard_of_move(&env, &class).await;
    // the fixture's `_check_move_constraints` raises nothing
    call(&wizard, "_check_move_id_constraints", &[]).await.unwrap();
}

#[tokio::test]
async fn test_selection_invoice_edi_format() {
    let (env, class) = wizard_fixture("test_amsend_selection", Object::new(), false);
    let wizard = wizard_record(&env, &class, Object::new()).await;
    // the selection of `res.partner.invoice_edi_format` is empty in base
    // account ("to extend", partner.py:648)
    let selection = value_of(call(&wizard, "_selection_invoice_edi_format", &[]).await.unwrap(), "selection");
    assert_eq!(selection, v!([]));
}

// ---------------------------------------------------------------------------
// The business methods and actions
// (account_move_send_wizard.py:355-410).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_sending_settings() {
    let (env, class) = wizard_fixture("test_amsend_settings", Object::new(), false);
    cache_user_partner(&env).await;
    let wizard = wizard_record(
        &env,
        &class,
        vals! {
            "move_id": v!(7),
            "sending_methods": v!(["email"]),
            "invoice_edi_format": v!("facturx"),
            "extra_edis": v!([]),
            "pdf_report_id": v!(3),
            "template_id": v!(5),
            "lang": v!("en_US"),
            "body": v!("<p>Invoice Body</p>"),
            "subject": v!("Invoice Subject"),
            "mail_partner_ids": v!([11]),
            "display_attachments_widget": v!(false),
        },
    )
    .await;
    let settings = value_of(call(&wizard, "_get_sending_settings", &[]).await.unwrap(), "_get_sending_settings");
    assert_eq!(
        settings,
        v!({
            "sending_methods": v!(["email"]),
            "invoice_edi_format": v!("facturx"),
            "extra_edis": v!([]),
            "pdf_report": v!([3]),
            "author_user_id": v!(SUPERUSER_ID),
            "author_partner_id": v!(2),
            "mail_template": v!([5]),
            "mail_lang": v!("en_US"),
            "mail_body": v!("<p>Invoice Body</p>"),
            "mail_subject": v!("Invoice Subject"),
            "mail_partner_ids": v!([11]),
        }),
    );
}

#[tokio::test]
async fn test_action_download() {
    let (env, class) = wizard_fixture("test_amsend_download", Object::new(), false);
    let wizard = wizard_record(&env, &class, Object::new()).await;
    let action = value_of(
        call(&wizard, "_action_download", &[Value::from_vec(vec![Value::Int(3), Value::Int(4)])]).await.unwrap(),
        "_action_download",
    );
    assert_eq!(
        action,
        v!({"type": "ir.actions.act_url", "url": "/account/download_invoice_attachments/3,4", "close": true}),
    );
    // no attachment: an empty id list in the url
    let action = value_of(call(&wizard, "_action_download", &[v!(false)]).await.unwrap(), "_action_download");
    assert_eq!(
        action,
        v!({"type": "ir.actions.act_url", "url": "/account/download_invoice_attachments/", "close": true}),
    );
}

#[tokio::test]
async fn test_action_send_and_print_close() {
    let (env, class) = wizard_fixture("test_amsend_send_close", Object::new(), false);
    cache_user_partner(&env).await;
    // email sending, no manual method: the wizard just closes
    let wizard = wizard_of_move(&env, &class).await;
    cache_values(
        &env,
        &wizard,
        vals! {
            "alerts": v!({}),
            "sending_methods": v!(["email"]),
            "invoice_edi_format": v!("facturx"),
            "extra_edis": v!([]),
            "pdf_report_id": v!(3),
            "template_id": v!(5),
            "lang": v!("en_US"),
            "body": v!("<p>Invoice Body</p>"),
            "subject": v!("Invoice Subject"),
            "mail_partner_ids": v!([11]),
            "display_attachments_widget": v!(false),
        },
    )
    .await;
    let action = value_of(call(&wizard, "action_send_and_print", &[]).await.unwrap(), "action_send_and_print");
    assert_eq!(action, v!({"type": "ir.actions.act_window_close"}));
}

#[tokio::test]
async fn test_action_send_and_print_manual_download() {
    let (env, class) = wizard_fixture("test_amsend_send_manual", Object::new(), true);
    cache_user_partner(&env).await;
    // manual sending with generated attachments: the attachments are offered
    // for download
    let wizard = wizard_of_move(&env, &class).await;
    cache_values(
        &env,
        &wizard,
        vals! {
            "alerts": v!({}),
            "sending_methods": v!(["manual"]),
            "invoice_edi_format": v!(false),
            "extra_edis": v!([]),
            "pdf_report_id": v!(3),
            "display_attachments_widget": v!(false),
        },
    )
    .await;
    let action = value_of(call(&wizard, "action_send_and_print", &[]).await.unwrap(), "action_send_and_print");
    assert_eq!(
        action,
        v!({"type": "ir.actions.act_url", "url": "/account/download_invoice_attachments/9", "close": true}),
    );
}

#[tokio::test]
async fn test_create_mail_template_requires_a_valid_model() {
    let (env, class) = wizard_fixture("test_amsend_create_template_no_model", Object::new(), false);
    // no model in the context: UserError
    let wizard = wizard_record(&env, &class, vals! {"move_id": v!(7), "model": v!(false)}).await;
    let err = call(&wizard, "create_mail_template", &[]).await.unwrap_err();
    assert!(err.is_user_error(), "{err}");
    assert_eq!(err.to_string(), "Template creation from composer requires a valid model.");

    // a model that is not loaded either
    let wizard = wizard_record_at(&env, &class, 2, vals! {"move_id": v!(7), "model": v!("not.a.model")}).await;
    let err = call(&wizard, "create_mail_template", &[]).await.unwrap_err();
    assert!(err.is_user_error(), "{err}");
}
