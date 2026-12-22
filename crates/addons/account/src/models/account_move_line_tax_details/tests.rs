//! Tests of this unit (no database needed): the two `ModelDef` descriptions,
//! the method registration tables, the [`MovesData`] dict stand-in and the
//! pure-logic methods, exercised on a fixture registry (`Registry::init` +
//! `Environment::null_cursor`).

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::addon::ModelDef;
use odoo_orm::registry::Registry;
use odoo_orm::records::Records;

use super::{AccountMoveLine, AccountMoveSend};
use super::shared::{call_value, MovesData};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// The fixture stand-in for `account.move.is_sale_document`.
    async fn move_is_sale_document(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // include_receipts argument, standing for the move_type of the fixture
        let include_receipts = args.first().cloned().unwrap_or(Value::Bool(false));
        Ok(Ret::Value(include_receipts))
    }
}

odoo_orm::method! {
    /// The fixture stand-in for `account.move._is_action_report_available`.
    async fn move_is_action_report_available(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// The fixture stand-in for `account.move._get_mail_template`: no template.
    async fn move_get_mail_template(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// The fixture stand-in for `account.move._get_invoice_report_filename`.
    async fn move_get_invoice_report_filename(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!("invoice_1.pdf")))
    }
}

odoo_orm::method! {
    /// The fixture stand-in for
    /// `account.move._partner_find_from_emails_single`: no partner found.
    async fn move_partner_find_from_emails_single(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Records(_recs.model("res.partner").browse(())))
    }
}

odoo_orm::method! {
    /// The fixture stand-in for `mail.template._render_lang`: no lang.
    async fn template_render_lang(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

odoo_orm::method! {
    /// The fixture stand-in for `ir.model.data._xmlid_to_res_model_res_id`:
    /// `account.account_invoices` resolves to `ir.actions.report[7]`, the
    /// other xml ids to nothing (environments.py `env.ref` resolves through it).
    async fn xmlid_to_res_model_res_id(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let xmlid = args.first().and_then(Value::as_str).unwrap_or("");
        if xmlid == "account.account_invoices" {
            return Ok(Ret::Value(v!(["ir.actions.report", 7])));
        }
        Ok(Ret::Value(v!(["", 0])))
    }
}

odoo_orm::method! {
    /// The fixture stand-in for `ir.default._get_model_defaults`: no defaults
    /// (`default_get` of any model consults it, models_defaults.rs).
    async fn ir_default_get_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

odoo_orm::method! {
    /// The fixture stand-in for `ir.actions.report.exists`: the null cursor
    /// never returns the browsed rows, so `env.ref` would never resolve.
    async fn report_exists(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Records(_recs.clone()))
    }
}

/// A minimal registry exercising the methods of this unit without a database
/// (the null cursor executes every statement successfully and returns no
/// rows). The classes of the comodels carry the fields the ported bodies read.
fn fixture_env() -> Environment {
    let mut registry = Registry::init("test_db_account_move_send", Vec::new());

    // `ir.default` — every model's `default_get` consults it
    // (`env['ir.default']._get_model_defaults(model_name)`)
    let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    ir_default.fields.insert("id".into(), FieldDef::id());
    ir_default.methods.insert(
        "_get_model_defaults".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new(
            "_get_model_defaults",
            ir_default_get_model_defaults,
        )])),
    );
    registry.set_model("ir.default", Arc::new(ir_default));

    // `account.move.send` — this unit's methods, by name
    let mut send_class = ModelClass::new("account.move.send", AccountMoveSend.meta());
    for method in AccountMoveSend.methods() {
        let name = method.name;
        send_class
            .methods
            .insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
    }
    send_class.fields.insert("id".into(), FieldDef::id());
    registry.set_model("account.move.send", Arc::new(send_class));

    // `account.move` — this unit's AccountMoveLine extension methods, the
    // fields the bodies read and the stand-ins of the other unit's methods
    let mut move_class = ModelClass::new("account.move", ModelMeta::new("account.move"));
    for method in AccountMoveLine.methods() {
        let name = method.name;
        move_class
            .methods
            .insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
    }
    for (name, func) in [
        ("is_sale_document", move_is_sale_document as odoo_orm::method::MethodFn),
        ("_is_action_report_available", move_is_action_report_available as odoo_orm::method::MethodFn),
        ("_get_mail_template", move_get_mail_template as odoo_orm::method::MethodFn),
        ("_get_invoice_report_filename", move_get_invoice_report_filename as odoo_orm::method::MethodFn),
        ("_partner_find_from_emails_single", move_partner_find_from_emails_single as odoo_orm::method::MethodFn),
    ] {
        move_class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![Method::new(name, func)])));
    }
    for (name, field) in [
        ("id", FieldDef::id()),
        ("name", FieldDef::char("name")),
        ("state", FieldDef::char("state")),
        ("move_type", FieldDef::char("move_type")),
        ("type_name", FieldDef::char("type_name")),
        ("sending_data", FieldDef::json("sending_data")),
        ("is_move_sent", FieldDef::boolean("is_move_sent")),
        ("partner_id", FieldDef::many2one("partner_id", "res.partner")),
        ("commercial_partner_id", FieldDef::many2one("commercial_partner_id", "res.partner")),
        ("company_id", FieldDef::many2one("company_id", "res.company")),
        ("journal_id", FieldDef::many2one("journal_id", "account.journal")),
        ("invoice_pdf_report_id", FieldDef::many2one("invoice_pdf_report_id", "ir.attachment")),
        ("message_main_attachment_id", FieldDef::many2one("message_main_attachment_id", "ir.attachment")),
        ("invoice_template_pdf_report_id", FieldDef::many2one("invoice_template_pdf_report_id", "ir.actions.report")),
    ] {
        move_class.fields.insert(name.to_string(), field);
    }
    registry.set_model("account.move", Arc::new(move_class));

    // `account.move.line` — the fields the tax-details search reads
    let mut line_class = ModelClass::new("account.move.line", ModelMeta::new("account.move.line"));
    for method in AccountMoveLine.methods() {
        let name = method.name;
        line_class
            .methods
            .insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
    }
    line_class.fields.insert("id".into(), FieldDef::id());
    line_class.fields.insert("display_type".into(), FieldDef::char("display_type"));
    line_class.fields.insert("move_id".into(), FieldDef::many2one("move_id", "account.move"));
    registry.set_model("account.move.line", Arc::new(line_class));

    // `res.users` / `res.partner` / `res.company`
    let mut users_class = ModelClass::new("res.users", ModelMeta::new("res.users"));
    users_class.fields.insert("id".into(), FieldDef::id());
    users_class.fields.insert("partner_id".into(), FieldDef::many2one("partner_id", "res.partner"));
    registry.set_model("res.users", Arc::new(users_class));

    let mut partner_class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partner_class.fields.insert("id".into(), FieldDef::id());
    partner_class.fields.insert("email".into(), FieldDef::char("email"));
    partner_class.fields.insert("name".into(), FieldDef::char("name"));
    partner_class.fields.insert(
        "invoice_sending_method".into(),
        FieldDef::selection(
            "invoice_sending_method",
            SelectionSpec::Static(vec![
                ("email".to_string(), "Email".to_string()),
                ("post".to_string(), "By Post".to_string()),
            ]),
        ),
    );
    partner_class.fields.insert(
        "invoice_template_pdf_report_id".into(),
        FieldDef::many2one("invoice_template_pdf_report_id", "ir.actions.report"),
    );
    partner_class.fields.insert("invoice_edi_format".into(), FieldDef::char("invoice_edi_format"));
    registry.set_model("res.partner", Arc::new(partner_class));

    let mut company_class = ModelClass::new("res.company", ModelMeta::new("res.company"));
    company_class.fields.insert("id".into(), FieldDef::id());
    registry.set_model("res.company", Arc::new(company_class));

    // `mail.template` / `ir.actions.report` / `ir.attachment` / `mail.message`
    let mut template_class = ModelClass::new("mail.template", ModelMeta::new("mail.template"));
    template_class.methods.insert(
        "_render_lang".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_render_lang", template_render_lang)])),
    );
    for (name, field) in [
        ("id", FieldDef::id()),
        ("name", FieldDef::char("name")),
        ("use_default_to", FieldDef::boolean("use_default_to")),
        ("email_cc", FieldDef::char("email_cc")),
        ("email_to", FieldDef::char("email_to")),
        ("partner_to", FieldDef::char("partner_to")),
        ("partner_cc", FieldDef::char("partner_cc")),
        ("auto_delete", FieldDef::boolean("auto_delete")),
        ("mail_server_id", FieldDef::many2one("mail_server_id", "ir.mail.server")),
        ("attachment_ids", FieldDef::one2many("attachment_ids", "ir.attachment", "res_id")),
        (
            "report_template_ids",
            FieldDef::many2many("report_template_ids", "ir.actions.report", "mail_template_report_rel", "mail_template_id", "report_id"),
        ),
    ] {
        template_class.fields.insert(name.to_string(), field);
    }
    registry.set_model("mail.template", Arc::new(template_class));

    let mut report_class = ModelClass::new("ir.actions.report", ModelMeta::new("ir.actions.report"));
    report_class.fields.insert("id".into(), FieldDef::id());
    report_class.fields.insert("name".into(), FieldDef::char("name"));
    report_class.fields.insert("report_name".into(), FieldDef::char("report_name"));
    report_class.fields.insert("is_invoice_report".into(), FieldDef::boolean("is_invoice_report"));
    report_class.fields.insert("print_report_name".into(), FieldDef::char("print_report_name"));
    // `env.ref` dispatches `exists` on the resolved record; the stand-in
    // returns the recordset itself (the null cursor never returns rows)
    report_class.methods.insert(
        "exists".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new("exists", report_exists)])),
    );
    registry.set_model("ir.actions.report", Arc::new(report_class));

    let mut attachment_class = ModelClass::new("ir.attachment", ModelMeta::new("ir.attachment"));
    attachment_class.fields.insert("id".into(), FieldDef::id());
    attachment_class.fields.insert("name".into(), FieldDef::char("name"));
    attachment_class.fields.insert("mimetype".into(), FieldDef::char("mimetype"));
    attachment_class.fields.insert("raw".into(), FieldDef::binary("raw"));
    attachment_class.fields.insert("res_id".into(), FieldDef::integer("res_id"));
    attachment_class.fields.insert("res_model".into(), FieldDef::char("res_model"));
    registry.set_model("ir.attachment", Arc::new(attachment_class));

    let mut message_class = ModelClass::new("mail.message", ModelMeta::new("mail.message"));
    message_class.fields.insert("id".into(), FieldDef::id());
    message_class.fields.insert(
        "attachment_ids".into(),
        FieldDef::one2many("attachment_ids", "ir.attachment", "res_id"),
    );
    registry.set_model("mail.message", Arc::new(message_class));

    let mut ir_model_data = ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"));
    ir_model_data.methods.insert(
        "_xmlid_to_res_model_res_id".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_xmlid_to_res_model_res_id", xmlid_to_res_model_res_id)])),
    );
    registry.set_model("ir.model.data", Arc::new(ir_model_data));

    // `account.journal` / `ir.mail.server` — the comodels whose fields the
    // bodies read (`invoice_template_pdf_report_id` on the journal)
    let mut journal_class = ModelClass::new("account.journal", ModelMeta::new("account.journal"));
    journal_class.fields.insert("id".into(), FieldDef::id());
    journal_class.fields.insert(
        "invoice_template_pdf_report_id".into(),
        FieldDef::many2one("invoice_template_pdf_report_id", "ir.actions.report"),
    );
    registry.set_model("account.journal", Arc::new(journal_class));
    let mut mail_server_class = ModelClass::new("ir.mail.server", ModelMeta::new("ir.mail.server"));
    mail_server_class.fields.insert("id".into(), FieldDef::id());
    registry.set_model("ir.mail.server", Arc::new(mail_server_class));

    // The base model methods (the recordset, access, write and search methods
    // dispatched by the field reads/writes and by `env.ref`) on the fixture
    // records.
    for name in [
        "account.move",
        "account.move.line",
        "account.move.send",
        "res.users",
        "res.partner",
        "account.journal",
        "ir.mail.server",
        "res.company",
        "mail.template",
        "mail.message",
        "ir.attachment",
        "ir.actions.report",
        "ir.model.data",
        "ir.default",
    ] {
        let mut class = ModelClass::new(name, ModelMeta::new(name));
        // the fixture declares no log-access columns (`create_uid`, ...)
        class.meta.log_access = false;
        let mut methods = Vec::new();
        for bundle in [
            odoo_orm::models_recordset::base_methods(),
            odoo_orm::models_access::base_methods(),
            odoo_orm::models_fields_access::base_methods(),
            odoo_orm::models_read::base_methods(),
            odoo_orm::models_write::base_methods(),
            odoo_orm::models_create::base_methods(),
            odoo_orm::models_search::base_methods(),
            odoo_orm::models_defaults::base_methods(),
            odoo_orm::models_misc::base_methods(),
            odoo_orm::models_recompute::base_methods(),
            odoo_orm::models_display_name::base_methods(),
            odoo_orm::models_company::base_methods(),
            odoo_orm::models_translations::base_methods(),
            odoo_orm::models_onchange::base_methods(),
            odoo_orm::models_read_group::base_methods(),
            odoo_orm::models_import_export::base_methods(),
            odoo_orm::models_copy::base_methods(),
            odoo_orm::models_schema::base_methods(),
        ] {
            methods.extend(bundle);
        }
        // keep whatever methods the classes above registered: the fixture
        // stand-ins and the unit's own methods take precedence over the base
        // bundles
        if let Some(existing) = registry.get_model(name).ok() {
            for (method_name, chain) in &existing.methods {
                class.methods.insert(method_name.clone(), Arc::clone(chain));
            }
            class.fields = existing.fields.clone();
        }
        for method in methods {
            let method_name = method.name;
            class
                .methods
                .entry(method_name.to_string())
                .or_insert_with(|| Arc::new(MethodChain::from_methods(vec![method])));
        }
        registry.set_model(name, Arc::new(class));
    }

    Environment::null_cursor(Arc::new(registry))
}

/// The `account.move.send` recordset of the fixture (the `self` of the
/// `@api.model` methods).
fn send_model(env: &Environment) -> Records {
    env.model("account.move.send")
}

/// A saved single move of the fixture (`move = env['account.move'].browse(id)`).
fn fixture_move(env: &Environment, id: i64) -> Records {
    env.model("account.move").browse(vec![id])
}

/// The kwargs of a dynamic call (the `vals!` literal only accepts literal
/// values, the tests build them from `Value`s).
fn kwargs(pairs: &[(&str, Value)]) -> Object {
    pairs.iter().map(|(key, value)| (key.to_string(), value.clone())).collect()
}

// ---------------------------------------------------------------------------
// The ModelDef descriptions
// ---------------------------------------------------------------------------

#[test]
fn test_metas_match_the_python_classes() {
    // AccountMoveLine: `_inherit = 'account.move.line'`, no `_name`
    let line_meta = AccountMoveLine.meta();
    assert_eq!(AccountMoveLine.module(), "account");
    assert_eq!(line_meta.name, None);
    assert_eq!(line_meta.inherit, vec!["account.move.line".to_string()]);

    // AccountMoveSend: `_name = 'account.move.send'`, AbstractModel
    let send_meta = AccountMoveSend.meta();
    assert_eq!(send_meta.name.as_deref(), Some("account.move.send"));
    assert_eq!(send_meta.description.as_deref(), Some("Shared Send Invoice Wizard Functions"));
    assert!(send_meta.abstract_);
    assert!(send_meta.inherit.is_empty());
    // neither class declares fields in the ported ranges
    assert!(AccountMoveLine.fields().is_empty());
    assert!(AccountMoveSend.fields().is_empty());
}

#[test]
fn test_defs_lists_the_two_classes_in_python_order() {
    let defs = super::defs();
    assert_eq!(defs.len(), 2);
    // account_move_line_tax_details.py first, then account_move_send.py
    assert_eq!(defs[0].meta().name, None);
    assert_eq!(defs[0].meta().inherit, vec!["account.move.line".to_string()]);
    assert_eq!(defs[1].meta().name.as_deref(), Some("account.move.send"));
}

#[test]
fn test_methods_are_registered_in_python_order() {
    let line_names: Vec<&str> = AccountMoveLine.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        line_names,
        vec![
            "_get_extra_query_base_tax_line_mapping",
            "_get_query_tax_details_aml_fields",
            "_get_query_tax_details",
            "_get_query_tax_details_from_domain",
        ]
    );
    let send_names: Vec<&str> = AccountMoveSend.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        send_names,
        vec![
            // === DEFAULTS ===
            "_get_default_sending_methods",
            "_get_all_extra_edis",
            "_get_default_extra_edis",
            "_get_default_invoice_edi_format",
            "_get_default_pdf_report_id",
            "_get_default_mail_template_id",
            "_get_default_sending_settings",
            "_get_applicable_sending_methods",
            // === ALERTS ===
            "_get_alerts",
            // === MAIL ===
            "_get_mail_default_field_value_from_template",
            "_get_default_mail_lang",
            "_get_default_mail_body",
            "_get_default_mail_subject",
            "_get_default_mail_partner_ids",
            // === ATTACHMENTS ===
            "_get_default_mail_attachments_widget",
            "_get_placeholder_mail_attachments_data",
            "_get_placeholder_mail_template_dynamic_attachments_data",
            "_get_invoice_extra_attachments",
            "_get_invoice_extra_attachments_data",
            "_get_mail_template_attachments_data",
            // === HELPERS ===
            "_raise_danger_alerts",
            "_check_move_constraints",
            "_get_move_constraints",
            "_check_invoice_report",
            "_format_error_text",
            "_format_error_html",
            "_display_attachments_widget",
            "_is_applicable_to_company",
            "_is_applicable_to_move",
            // === DOCUMENTS ===
            "_hook_invoice_document_before_pdf_report_render",
            "_prepare_invoice_pdf_report",
            "_prepare_invoice_proforma_pdf_report",
            "_hook_invoice_document_after_pdf_report_render",
            "_link_invoice_documents",
            "_hook_if_errors",
            "_hook_if_success",
            "_send_notifications_to_partners",
            "_send_mail",
            "_get_mail_layout",
            "_get_mail_params",
            "_generate_dynamic_reports",
            "_send_mails",
            "_can_commit",
            "_call_web_service_before_invoice_pdf_render",
            "_call_web_service_after_invoice_pdf_render",
            "_generate_invoice_documents",
            "_generate_invoice_fallback_documents",
            // === GENERATE ===
            "_check_sending_data",
            "_generate_and_send_invoices_post_commit",
            "_generate_and_send_pending_invoices",
            "_generate_and_send_invoices",
        ]
    );
    // every method of the send class is `@api.model` but `_check_sending_data`
    for method in AccountMoveSend.methods() {
        assert_eq!(
            method.flags.model,
            method.name != "_check_sending_data",
            "{}: @api.model flag",
            method.name,
        );
    }
}

// ---------------------------------------------------------------------------
// MovesData
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_moves_data_roundtrip_and_lookup() {
    let env = fixture_env();
    let model = env.model("account.move");
    let moves = model.browse(vec![3, 5]);
    let mut data = MovesData::from_moves(&moves, |move_| {
        let mut vals = Object::new();
        vals.insert("sending_methods".to_string(), v!(["email"]));
        vals.insert("who".to_string(), Value::from(format!("move {}", move_.ids()[0].to_value())));
        Ok(vals)
    })
    .unwrap();
    assert_eq!(data.len(), 2);

    // dict lookups by record, including a sudoed record (Python compares the
    // recordsets by ids, whatever their environment)
    let plain = model.browse(vec![3]);
    let sudoed = plain.sudo(true);
    assert!(data.get(&plain).is_some());
    assert!(data.get(&sudoed).is_some());
    assert_eq!(
        data.get_or_err(&sudoed, "test").unwrap().get("who").and_then(Value::as_str),
        Some("move 3"),
    );

    // `d[key] = value` replaces in place, `d.get` misses on unknown keys
    let unknown = model.browse(vec![8]);
    assert!(data.get(&unknown).is_none());
    data.insert(model.browse(vec![3]), kwargs(&[("sending_methods", v!(["post"]))]));
    assert_eq!(data.get(&plain).unwrap().get("sending_methods"), Some(&v!(["post"])));
    assert_eq!(data.len(), 2);

    // the dynamic-call form: a list of (move_ids, vals) pairs
    let value = data.to_value().unwrap();
    let parsed = MovesData::from_value(&value, &model).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed.get(&model.browse(vec![5])).unwrap().get("sending_methods"), Some(&v!(["email"])));

    // subsets and merging back (the mutating-method convention)
    let selection = vec![1];
    let mut subset = data.subset(&selection).unwrap();
    subset.entry_mut(0).1.insert("error".to_string(), v!({"retry": true}));
    data.merge(&subset);
    assert_eq!(data.get(&model.browse(vec![5])).unwrap().get("error"), Some(&v!({"retry": true})));
    assert!(data.get(&plain).unwrap().get("error").is_none());
}

// ---------------------------------------------------------------------------
// The helpers
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_move_constraints() {
    let env = fixture_env();
    let recs = send_model(&env);
    // a posted sale document has no constraint
    let posted = fixture_move(&env, 1);
    posted.set("state", v!("posted")).await.unwrap();
    let constraints = call_value(
        recs.call("_get_move_constraints", &[super::shared::rec_ids_value(&posted).unwrap()], &Object::new())
            .await
            .unwrap(),
    );
    assert!(constraints.as_object().unwrap().is_empty());
    // a draft move: not_posted only (the fixture `is_sale_document` stand-in
    // answers truthy for include_receipts=True)
    let draft = fixture_move(&env, 2);
    draft.set("state", v!("draft")).await.unwrap();
    let constraints = call_value(
        recs.call("_get_move_constraints", &[super::shared::rec_ids_value(&draft).unwrap()], &Object::new())
            .await
            .unwrap(),
    );
    let constraints = constraints.as_object().unwrap();
    assert_eq!(constraints.len(), 1);
    assert_eq!(
        constraints.get("not_posted").and_then(Value::as_str),
        Some("You can't generate invoices that are not posted."),
    );
}

#[tokio::test]
async fn test_check_move_constraints_raises_the_first_message() {
    let env = fixture_env();
    let recs = send_model(&env);
    let draft = fixture_move(&env, 2);
    draft.set("state", v!("draft")).await.unwrap();
    let err = recs
        .call("_check_move_constraints", &[super::shared::rec_ids_value(&draft).unwrap()], &Object::new())
        .await
        .unwrap_err();
    assert!(err.is_user_error(), "{err}");
    assert!(format!("{err}").contains("You can't generate invoices that are not posted."));
}

#[tokio::test]
async fn test_raise_danger_alerts_joins_the_danger_messages() {
    let env = fixture_env();
    let recs = send_model(&env);
    // only warnings: nothing raised
    let warnings = v!({
        "cron": v!({"level": "warning", "message": "just a warning"}),
        "other": v!({"level": "info", "message": "fyi"}),
    });
    recs.call("_raise_danger_alerts", &[warnings], &Object::new()).await.unwrap();
    // one danger alert: its message is raised
    let danger = v!({
        "missing_email": v!({"level": "danger", "message": "Partner(s) should have an email address."}),
        "cron": v!({"level": "warning", "message": "just a warning"}),
    });
    let err = recs.call("_raise_danger_alerts", &[danger], &Object::new()).await.unwrap_err();
    assert!(err.is_user_error(), "{err}");
    assert_eq!(format!("{err}"), "Partner(s) should have an email address.");
    // several danger alerts: the messages joined with newlines
    let danger = v!({
        "a": v!({"level": "danger", "message": "first"}),
        "b": v!({"level": "danger", "message": "second"}),
    });
    let err = recs.call("_raise_danger_alerts", &[danger], &Object::new()).await.unwrap_err();
    assert_eq!(format!("{err}"), "first\nsecond");
}

#[test]
fn test_format_error_text() {
    // a title only
    assert_eq!(
        super::helpers::format_error_text(&v!({"error_title": "boom"})).unwrap(),
        "boom",
    );
    // a title and errors
    assert_eq!(
        super::helpers::format_error_text(&v!({"error_title": "boom", "errors": v!(["one", "two"])})).unwrap(),
        "boom\n- one\n- two",
    );
    // Python: `'\n- '.join(error.get('errors', ''))` joins the characters of a
    // string value
    assert_eq!(
        super::helpers::format_error_text(&v!({"error_title": "boom", "errors": "ab"})).unwrap(),
        "boom\n- a\n- b",
    );
    // a non-iterable 'errors' is Python's TypeError
    let err = super::helpers::format_error_text(&v!({"error_title": "boom", "errors": null})).unwrap_err();
    assert!(err.to_string().contains("TypeError"), "{err}");
}

#[test]
fn test_format_error_html() {
    // a title only: the plain, unescaped title
    assert_eq!(
        super::helpers::format_error_html(&v!({"error_title": "<boom>"})).unwrap(),
        "<boom>",
    );
    // a title and errors: escaped title, one <li> per error
    assert_eq!(
        super::helpers::format_error_html(&v!({
            "error_title": "a<b",
            "errors": v!(["one & two", "three"]),
        }))
        .unwrap(),
        "a&lt;b<ul><li>one &amp; two</li><li>three</li></ul>",
    );
}

#[tokio::test]
async fn test_display_attachments_widget_and_is_applicable_to_move() {
    let env = fixture_env();
    let recs = send_model(&env);
    let result = call_value(
        recs
            .call("_display_attachments_widget", &[Value::Null, v!(["email", "post"])], &Object::new())
            .await
            .unwrap(),
    );
    assert!(result.is_truthy());
    let result = call_value(
        recs.call("_display_attachments_widget", &[Value::Null, v!(["post"])], &Object::new())
            .await
            .unwrap(),
    );
    assert!(!result.is_truthy());

    // `_is_applicable_to_move('email', move, mail_partner_ids=[...])`
    let move_ids = super::shared::rec_ids_value(&fixture_move(&env, 1)).unwrap();
    let result = call_value(
        recs
            .call("_is_applicable_to_move", &[v!("email"), move_ids.clone()], &kwargs(&[("mail_partner_ids", v!([1]))]))
            .await
            .unwrap(),
    );
    assert!(result.is_truthy());
    let result = call_value(
        recs
            .call("_is_applicable_to_move", &[v!("email"), move_ids.clone()], &kwargs(&[("mail_partner_ids", v!([]))]))
            .await
            .unwrap(),
    );
    assert!(!result.is_truthy());
    // without the mail_partner_ids key, or for another method: applicable
    let result = call_value(
        recs.call("_is_applicable_to_move", &[v!("email"), move_ids.clone()], &Object::new()).await.unwrap(),
    );
    assert!(result.is_truthy());
    let result = call_value(
        recs
            .call("_is_applicable_to_move", &[v!("post"), move_ids.clone()], &kwargs(&[("mail_partner_ids", v!([]))]))
            .await
            .unwrap(),
    );
    assert!(result.is_truthy());
    // `_is_applicable_to_company` is a TO OVERRIDE returning True
    let result = call_value(recs.call("_is_applicable_to_company", &[v!("email"), v!(1)], &Object::new()).await.unwrap());
    assert!(result.is_truthy());
}

#[tokio::test]
async fn test_get_all_extra_edis_and_default_extra_edis() {
    let env = fixture_env();
    let recs = send_model(&env);
    // the base `_get_all_extra_edis` returns {}
    let extra_edis = call_value(recs.call("_get_all_extra_edis", &[], &Object::new()).await.unwrap());
    assert!(extra_edis.as_object().unwrap().is_empty());
    // so the default extra EDIs of a move are []
    let move_ids = super::shared::rec_ids_value(&fixture_move(&env, 1)).unwrap();
    let defaults = call_value(recs.call("_get_default_extra_edis", &[move_ids], &Object::new()).await.unwrap());
    assert!(defaults.as_slice().unwrap().is_empty());
}

#[tokio::test]
async fn test_get_default_sending_settings_shape_and_order() {
    let env = fixture_env();
    let recs = send_model(&env);
    let move_ = fixture_move(&env, 4);
    let move_ids = super::shared::rec_ids_value(&move_).unwrap();
    let settings = call_value(recs.call("_get_default_sending_settings", &[move_ids], &Object::new()).await.unwrap());
    let settings_obj = settings.as_object().unwrap();
    // the insertion order of the Python dict
    let keys: Vec<&str> = settings_obj.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        vec![
            "sending_methods",
            "extra_edis",
            "pdf_report",
            "author_user_id",
            "author_partner_id",
            "invoice_edi_format",
            // the 'email' block
            "mail_template",
            "mail_lang",
            "mail_body",
            "mail_subject",
            "mail_partner_ids",
            "reply_to",
            // the attachments widget ('email' is in sending_methods)
            "mail_attachments_widget",
        ],
    );
    // the partner has no invoice_sending_method in the fixture: 'email'
    assert_eq!(settings_obj.get("sending_methods"), Some(&v!(["email"])));
    assert_eq!(settings_obj.get("extra_edis"), Some(&v!([])));
    // the default pdf report: account.account_invoices → ir.actions.report[7]
    assert_eq!(settings_obj.get("pdf_report"), Some(&v!([7])));
    // the author: the fixture env is a superuser environment (uid SUPERUSER_ID)
    assert_eq!(settings_obj.get("author_user_id"), Some(&v!(1)));
    // the mail block, with the fixture stand-ins (no template)
    assert_eq!(settings_obj.get("mail_template"), Some(&Value::Bool(false)));
    assert_eq!(settings_obj.get("mail_body"), Some(&Value::Null));
    assert_eq!(settings_obj.get("mail_subject"), Some(&Value::Null));
    // the placeholder of the pdf report
    let widget = settings_obj.get("mail_attachments_widget").and_then(Value::as_slice).unwrap();
    assert_eq!(widget.len(), 1);
    assert_eq!(widget[0].get("id").and_then(Value::as_str), Some("placeholder_invoice_1.pdf"));
    assert_eq!(widget[0].get("mimetype").and_then(Value::as_str), Some("application/pdf"));
    assert_eq!(widget[0].get("placeholder"), Some(&Value::Bool(true)));
}

#[tokio::test]
async fn test_get_default_sending_settings_custom_settings_win() {
    let env = fixture_env();
    let recs = send_model(&env);
    let move_ = fixture_move(&env, 4);
    let move_ids = super::shared::rec_ids_value(&move_).unwrap();
    // a custom mail_attachments_widget wins over the default one
    let settings = call_value(
        recs
            .call(
                "_get_default_sending_settings",
                &[move_ids.clone()],
                &kwargs(&[
                    ("sending_methods", v!(["email"])),
                    ("mail_attachments_widget", v!([v!({"id": "custom"})])),
                ]),
            )
            .await
            .unwrap(),
    );
    let settings_obj = settings.as_object().unwrap();
    assert_eq!(settings_obj.get("sending_methods"), Some(&v!(["email"])));
    assert_eq!(
        settings_obj.get("mail_attachments_widget").and_then(Value::as_slice).unwrap()[0].get("id"),
        Some(&v!("custom")),
    );
    // a post-only sending: no mail block and no widget key at all (the Python
    // inserts `mail_attachments_widget` inside `if self._display_attachments_widget(..)`)
    let settings = call_value(
        recs
            .call(
                "_get_default_sending_settings",
                &[move_ids],
                &kwargs(&[("sending_methods", v!(["post"]))]),
            )
            .await
            .unwrap(),
    );
    let settings_obj = settings.as_object().unwrap();
    assert_eq!(settings_obj.get("sending_methods"), Some(&v!(["post"])));
    assert!(settings_obj.get("mail_template").is_none());
    assert!(settings_obj.get("mail_partner_ids").is_none());
    assert!(settings_obj.get("mail_attachments_widget").is_none());
}

#[tokio::test]
async fn test_get_applicable_sending_methods() {
    let env = fixture_env();
    let recs = send_model(&env);
    let move_ = fixture_move(&env, 4);
    let move_ids = super::shared::rec_ids_value(&move_).unwrap();
    // the base `_is_applicable_to_move` with no mail_partner_ids key: 'post'
    // stays applicable even with an empty partner list
    let settings = kwargs(&[("sending_methods", v!(["post"])), ("mail_partner_ids", v!([]))]);
    let methods = call_value(
        recs
            .call("_get_applicable_sending_methods", &[move_ids.clone(), Value::Object(settings)], &Object::new())
            .await
            .unwrap(),
    );
    assert_eq!(methods.as_slice().unwrap(), &[v!("post")][..]);
    // the same settings, with 'email': not applicable without partners
    let settings = kwargs(&[("sending_methods", v!(["email", "post"])), ("mail_partner_ids", v!([]))]);
    let methods = call_value(
        recs
            .call("_get_applicable_sending_methods", &[move_ids, Value::Object(settings)], &Object::new())
            .await
            .unwrap(),
    );
    assert_eq!(methods.as_slice().unwrap(), &[v!("post")][..]);
}

#[tokio::test]
async fn test_check_sending_data_validates_the_sending_methods() {
    let env = fixture_env();
    let recs = send_model(&env);
    // posted moves, so `_check_move_constraints` passes
    let moves = env.model("account.move").browse(vec![1, 2]);
    moves.set("state", v!("posted")).await.unwrap();
    // the default pdf report resolved by `_check_invoice_report` is an invoice
    // report (the null cursor never returns the row, so the cache is primed)
    env.model("ir.actions.report")
        .browse(vec![7])
        .update_cache(vals!({"is_invoice_report": true}), false)
        .await
        .unwrap();
    let moves_ids = super::shared::rec_ids_value(&moves).unwrap();
    // a known sending method passes the assertion
    recs
        .call(
            "_check_sending_data",
            &[moves_ids.clone()],
            &kwargs(&[("sending_methods", v!(["email", "post"]))]),
        )
        .await
        .unwrap();
    // an unknown sending method is the Python AssertionError
    let err = recs
        .call(
            "_check_sending_data",
            &[moves_ids],
            &kwargs(&[("sending_methods", v!(["carrier_pigeon"]))]),
        )
        .await
        .unwrap_err();
    assert!(!err.is_user_error(), "{err}");
    assert!(format!("{err}").contains("carrier_pigeon"), "{err}");
}

#[tokio::test]
async fn test_generate_and_send_pending_invoices_schedules_after_commit() {
    let env = fixture_env();
    let recs = send_model(&env);
    let moves = env.model("account.move").browse(vec![1]);
    // in the tests `config().test_enable` is false, so the decorator schedules
    // the body on the post-commit callbacks and returns at once
    let ret = recs
        .call("_generate_and_send_pending_invoices", &[super::shared::rec_ids_value(&moves).unwrap()], &Object::new())
        .await
        .unwrap();
    assert!(matches!(ret, Ret::None));
    // the empty selection locks nothing and returns immediately
    let no_settings = Object::new();
    let empty = generate_and_send_pending_invoices_body_impl(&recs, &moves, false, true, false, &no_settings);
    empty.await.unwrap();
}

/// The private body of `_generate_and_send_pending_invoices`, exposed for the
/// tests through the unit module.
async fn generate_and_send_pending_invoices_body_impl(
    recs: &Records,
    moves: &Records,
    from_cron: bool,
    allow_raising: bool,
    allow_fallback_pdf: bool,
    custom_settings: &Object,
) -> OdooResult<()> {
    super::generate::generate_and_send_pending_invoices_body(
        recs,
        moves,
        from_cron,
        allow_raising,
        allow_fallback_pdf,
        custom_settings,
    )
    .await
}

#[test]
fn test_can_commit_follows_the_test_flag() {
    assert_eq!(super::documents::can_commit_impl(), !odoo::config::config().test_enable);
}

#[tokio::test]
async fn test_get_mail_layout() {
    let env = fixture_env();
    let recs = send_model(&env);
    let layout = call_value(recs.call("_get_mail_layout", &[], &Object::new()).await.unwrap());
    assert_eq!(layout.as_str(), Some("mail.mail_notification_layout_with_responsible_signature"));
}

#[tokio::test]
async fn test_get_move_constraints_of_an_empty_constraint_set_passes() {
    let env = fixture_env();
    let recs = send_model(&env);
    // a posted move passes `_check_move_constraints`
    let posted = fixture_move(&env, 1);
    posted.set("state", v!("posted")).await.unwrap();
    recs
        .call("_check_move_constraints", &[super::shared::rec_ids_value(&posted).unwrap()], &Object::new())
        .await
        .unwrap();
}
