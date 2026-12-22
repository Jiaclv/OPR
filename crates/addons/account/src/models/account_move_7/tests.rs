//! Tests of the `account.move` extension ported by this unit (no database
//! needed): the meta and the method registration table, the constant-return
//! hooks, `get_import_templates`, the `_field_will_change` family and the
//! `_disable_recursion` body closure (on a null cursor, which makes every
//! statement succeed without a server).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use chrono::NaiveDate;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::prelude::{Id, Records};
use odoo_orm::registry::Registry;

use super::hooks;
use super::tooling;
use super::{defs, AccountMove7};

method! {
    /// `ir.default._get_model_defaults(model_name)` stand-in of the fixture:
    /// no defaults (the base port answers from the database; the null-cursor
    /// fixture carries none).
    async fn fixture_get_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

/// A registry with the `account.move` extension of this unit registered, on a
/// null cursor (every statement succeeds, queries return no rows). The
/// returned class is the one registered in the registry, so recordsets built
/// from it compare equal to the ones `env.model(..)` browses.
fn fixture() -> (Environment, Arc<ModelClass>) {
    let def = AccountMove7;
    let mut class = ModelClass::new("account.move", ModelMeta::new("account.move"));
    class.fields.insert("id".into(), FieldDef::id());
    class.fields.insert("name".into(), FieldDef::char("name"));
    class.fields.insert("company_id".into(), FieldDef::many2one("company_id", "res.company"));
    class.fields.insert(
        "message_main_attachment_id".into(),
        FieldDef::many2one("message_main_attachment_id", "ir.attachment"),
    );
    class.fields.insert("ref".into(), FieldDef::char("ref"));
    class.fields.insert("date".into(), FieldDef::date("date"));
    class.fields.insert(
        "line_ids".into(),
        FieldDef::one2many("line_ids", "account.move.line", "move_id"),
    );
    for method in def.methods() {
        class.methods.insert(
            method.name.to_string(),
            Arc::new(MethodChain::from_methods(vec![method])),
        );
    }
    let mut registry = Registry::init("test_db", Vec::new());
    // the minimal comodels the navigation of the tests needs
    for name in ["res.company", "ir.attachment", "account.move.line"] {
        registry
            .models
            .insert(name.into(), Arc::new(ModelClass::new(name, ModelMeta::new(name))));
    }
    // the `ir.default` stand-in `default_get` consults (no defaults)
    let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    ir_default.fields.insert("id".into(), FieldDef::id());
    ir_default.methods.insert(
        "_get_model_defaults".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new(
            "_get_model_defaults",
            fixture_get_model_defaults,
        )])),
    );
    registry.models.insert("ir.default".into(), Arc::new(ir_default));
    registry.models.insert("account.move".into(), Arc::new(class));
    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("account.move").expect("account.move registered");
    (env, class)
}

fn recs_with_one() -> (Environment, Records) {
    let (env, class) = fixture();
    let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
    (env, recs)
}

/// The value a `call` returned, as a `Value` (recordsets read as their ids).
async fn call_value_of(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    Ok(super::helpers::call_value(recs.call(method, args, kwargs).await?))
}

#[test]
fn test_meta_extends_account_move() {
    let def = AccountMove7;
    assert_eq!(def.module(), "account");
    let meta = def.meta();
    // a pure `_inherit = 'account.move'` extension without `_name`
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["account.move".to_string()]);
    // no field is declared in the range 7470-8501
    assert!(def.fields().is_empty());
}

#[test]
fn test_defs_lists_the_extension() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    let meta = defs[0].meta();
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit.as_slice(), &["account.move".to_string()]);
}

/// The methods of the range, in the Python file order (account_move.py
/// L7470-8501).
const EXPECTED_METHODS: &[&str] = &[
    "_get_invoice_next_payment_values",
    "_get_invoice_portal_extra_values",
    "_get_accounting_date",
    "_get_violated_lock_dates",
    "_get_lock_date_message",
    "_move_dict_to_preview_vals",
    "_generate_qr_code",
    "_generate_portal_payment_qr",
    "_get_portal_payment_link",
    "_generate_and_send",
    "_get_invoice_pdf_proforma",
    "_get_invoice_legal_documents",
    "_get_invoice_legal_documents_all",
    "_message_set_main_attachment_id",
    "_get_invoice_report_filename",
    "_get_invoice_mail_template_dynamic_report_filename",
    "_get_invoice_proforma_pdf_report_filename",
    "_prepare_edi_vals_to_export",
    "_get_discount_allocation_account",
    "_get_available_invoice_template_pdf_report_ids",
    "is_overdue_invoice",
    "_create_opening_balance_bank_statements",
    "_first_date",
    "_field_will_change",
    "_cleanup_write_orm_values",
    "_field_will_change_list",
    "_disable_recursion",
    "_mailing_get_default_domain",
    "_routing_check_route",
    "message_new",
    "_attachment_fields_to_clear",
    "_message_post_after_hook",
    "_creation_subtype",
    "_track_log_get_default_subtype",
    "_creation_message",
    "_notify_by_email_prepare_rendering_context",
    "_get_mail_thread_data_attachments",
    "_get_lang",
    "_conditional_add_to_compute",
    "_action_invoice_ready_to_be_sent",
    "_is_ready_to_be_sent",
    "_can_force_cancel",
    "_send_only_when_ready",
    "_invoice_paid_hook",
    "_get_lines_onchange_currency",
    "_get_invoice_in_payment_state",
    "_get_name_invoice_report",
    "_is_downpayment",
    "_refunds_origin_required",
    "_set_reversed_entry",
    "get_invoice_localisation_fields_required_to_invoice",
    "get_extra_print_items",
    "_get_move_zip_export_docs",
    "_get_move_lines_to_report",
    "_can_commit",
    "get_import_templates",
    "_get_document_attachments_to_sync",
    "get_cash_roundings",
    "_get_document_partner_ident_line",
];

#[test]
fn test_methods_are_registered_in_python_order() {
    let names: Vec<&str> = AccountMove7.methods().iter().map(|m| m.name).collect();
    assert_eq!(names.as_slice(), EXPECTED_METHODS);
}

#[test]
fn test_api_model_methods_are_flagged() {
    // the @api.model decorators of the range (account_move.py:7644, 7965,
    // 7970, 7991, 8042, 8063, 8316, 8348, 8419)
    let model_methods: Vec<&str> = AccountMove7
        .methods()
        .iter()
        .filter(|m| m.flags.model)
        .map(|m| m.name)
        .collect();
    assert_eq!(
        model_methods,
        vec![
            "_move_dict_to_preview_vals",
            "_first_date",
            "_field_will_change",
            "_cleanup_write_orm_values",
            "_routing_check_route",
            "message_new",
            "_get_invoice_in_payment_state",
            "get_invoice_localisation_fields_required_to_invoice",
            "get_import_templates",
        ]
    );
}

#[tokio::test]
async fn test_constant_hooks() {
    let (_, recs) = recs_with_one();

    // _is_downpayment() (account_move.py:8329)
    assert_eq!(call_value_of(&recs, "_is_downpayment", &[], &Object::new()).await.unwrap(), v!(false));
    // _refunds_origin_required() (account_move.py:8335)
    assert_eq!(
        call_value_of(&recs, "_refunds_origin_required", &[], &Object::new()).await.unwrap(),
        v!(false)
    );
    // _get_invoice_in_payment_state() (account_move.py:8316)
    assert_eq!(
        call_value_of(&recs, "_get_invoice_in_payment_state", &[], &Object::new()).await.unwrap(),
        v!("paid")
    );
    // _get_name_invoice_report() (account_move.py:8323)
    assert_eq!(
        call_value_of(&recs, "_get_name_invoice_report", &[], &Object::new()).await.unwrap(),
        v!("account.report_invoice_document")
    );
    // _is_ready_to_be_sent() (account_move.py:8283)
    assert_eq!(
        call_value_of(&recs, "_is_ready_to_be_sent", &[], &Object::new()).await.unwrap(),
        v!(true)
    );
    // _can_force_cancel() (account_move.py:8291)
    assert_eq!(
        call_value_of(&recs, "_can_force_cancel", &[], &Object::new()).await.unwrap(),
        v!(false)
    );
    // get_invoice_localisation_fields_required_to_invoice(country_id)
    // (account_move.py:8348)
    assert_eq!(
        call_value_of(
            &recs,
            "get_invoice_localisation_fields_required_to_invoice",
            &[v!(23)],
            &Object::new(),
        )
        .await
        .unwrap(),
        v!([])
    );
    // get_extra_print_items() (account_move.py:8360)
    assert_eq!(
        call_value_of(&recs, "get_extra_print_items", &[], &Object::new()).await.unwrap(),
        v!([])
    );
    // _generate_portal_payment_qr() / _get_portal_payment_link()
    // (account_move.py:7701, 7708)
    assert_eq!(
        call_value_of(&recs, "_generate_portal_payment_qr", &[], &Object::new()).await.unwrap(),
        Value::Null
    );
    assert_eq!(
        call_value_of(&recs, "_get_portal_payment_link", &[], &Object::new()).await.unwrap(),
        Value::Null
    );
    // _invoice_paid_hook / _action_invoice_ready_to_be_sent return None
    assert!(matches!(
        recs.call("_invoice_paid_hook", &[], &Object::new()).await.unwrap(),
        Ret::None
    ));
    assert!(matches!(
        recs.call("_action_invoice_ready_to_be_sent", &[], &Object::new()).await.unwrap(),
        Ret::None
    ));
}

#[tokio::test]
async fn test_mailing_get_default_domain() {
    // _mailing_get_default_domain(mailing) (account_move.py:8039)
    let (_, recs) = recs_with_one();
    let domain =
        call_value_of(&recs, "_mailing_get_default_domain", &[], &Object::new()).await.unwrap();
    assert_eq!(
        domain,
        v!(["&", v!(["move_type", "=", "out_invoice"]), v!(["state", "=", "posted"])])
    );
}

#[tokio::test]
async fn test_get_lines_onchange_currency_and_document_attachments() {
    let (env, recs) = recs_with_one();
    // the o2m and the main attachment read from the cache: the null cursor
    // returns no rows, so the navigation gives empty recordsets

    // _get_lines_onchange_currency() (account_move.py:8312)
    let lines = recs.call("_get_lines_onchange_currency", &[], &Object::new()).await.unwrap();
    let Ret::Records(lines) = lines else {
        panic!("expected a recordset");
    };
    assert_eq!(lines.model_name(), "account.move.line");
    assert!(lines.is_empty());

    // _get_document_attachments_to_sync() (account_move.py:8451)
    let attachments = recs
        .call("_get_document_attachments_to_sync", &[], &Object::new())
        .await
        .unwrap();
    let Ret::Records(attachments) = attachments else {
        panic!("expected a recordset");
    };
    assert_eq!(attachments.model_name(), "ir.attachment");
    assert!(attachments.is_empty());
    let _ = env;
}

#[tokio::test]
async fn test_get_import_templates_per_move_type() {
    // get_import_templates() (account_move.py:8419)
    let (_, recs) = recs_with_one();
    for (move_type, expected) in [
        ("entry", "/account/static/xls/misc_operations_import_template.xlsx"),
        (
            "out_invoice",
            "/account/static/xls/customer_invoices_credit_notes_import_template.xlsx",
        ),
        (
            "out_refund",
            "/account/static/xls/customer_invoices_credit_notes_import_template.xlsx",
        ),
        (
            "in_invoice",
            "/account/static/xls/vendor_bills_refunds_import_template.xlsx",
        ),
        (
            "in_refund",
            "/account/static/xls/vendor_bills_refunds_import_template.xlsx",
        ),
    ] {
        let templates = call_value_of(
            &recs.with_context(vals! {"default_move_type": move_type}),
            "get_import_templates",
            &[],
            &Object::new(),
        )
        .await
        .unwrap();
        let items = templates.as_slice().unwrap();
        assert_eq!(items.len(), 1, "{move_type}");
        assert_eq!(
            items[0].as_object().unwrap().get("template").unwrap().as_str().unwrap(),
            expected,
            "{move_type}"
        );
    }
    // any other move type (or none) gives no template
    let templates =
        call_value_of(&recs, "get_import_templates", &[], &Object::new()).await.unwrap();
    assert_eq!(templates, v!([]));
    let templates = call_value_of(
        &recs.with_context(vals! {"default_move_type": "out_receipt"}),
        "get_import_templates",
        &[],
        &Object::new(),
    )
    .await
    .unwrap();
    assert_eq!(templates, v!([]));
}

#[tokio::test]
async fn test_field_will_change_compares_the_field_values() {
    // _field_will_change(record, vals, field_name) (account_move.py:7970)
    let (_, recs) = recs_with_one();
    recs.update_cache(
        vals! {
            "company_id": v!(5),
            "ref": "x",
        },
        false,
    )
    .await
    .unwrap();
    recs.update_cache(
        vals! {"date": Value::Date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())},
        false,
    )
    .await
    .unwrap();
    let record_ref = super::helpers::record_reference(&recs).unwrap();

    // a field name absent from vals is never a change
    let will_change = call_value_of(
        &recs,
        "_field_will_change",
        &[record_ref.clone(), Value::Object(vals! {"company_id": v!(5)}), v!("ref")],
        &Object::new(),
    )
    .await
    .unwrap();
    assert_eq!(will_change, v!(false));

    // many2one: the id compare
    for (new_id, expected) in [(5, false), (7, true)] {
        let will_change = call_value_of(
            &recs,
            "_field_will_change",
            &[
                record_ref.clone(),
                Value::Object(vals! {"company_id": v!(new_id)}),
                v!("company_id"),
            ],
            &Object::new(),
        )
        .await
        .unwrap();
        assert_eq!(will_change, v!(expected), "company_id={new_id}");
    }

    // the generic comparison (char / date — the date cache values are
    // `Value::Date`, like the field conversions make them)
    for (field, new_value, expected) in [
        ("ref", v!("x"), false),
        ("ref", v!("y"), true),
        ("date", Value::Date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()), false),
        ("date", Value::Date(NaiveDate::from_ymd_opt(2024, 1, 2).unwrap()), true),
    ] {
        let mut vals = Object::new();
        vals.insert(field.to_string(), new_value.clone());
        let will_change = call_value_of(
            &recs,
            "_field_will_change",
            &[record_ref.clone(), Value::Object(vals), Value::from(field)],
            &Object::new(),
        )
        .await
        .unwrap();
        assert_eq!(will_change, v!(expected), "{field}={new_value}");
    }

    // a field unknown to the record is an internal error (Python: KeyError)
    let error = recs
        .call(
            "_field_will_change",
            &[record_ref.clone(), Value::Object(vals! {"nope": v!(1)}), v!("nope")],
            &Object::new(),
        )
        .await
        .unwrap_err();
    assert!(format!("{error}").contains("nope"), "{error}");
}

#[tokio::test]
async fn test_cleanup_write_orm_values() {
    // _cleanup_write_orm_values(record, vals) (account_move.py:7991)
    let (_, recs) = recs_with_one();
    recs.update_cache(vals! {"ref": "x", "date": v!("2024-01-01")}, false).await.unwrap();
    let record_ref = super::helpers::record_reference(&recs).unwrap();

    // 'ref' does not change → dropped; 'date' changes → kept
    let cleaned = call_value_of(
        &recs,
        "_cleanup_write_orm_values",
        &[
            record_ref.clone(),
            Value::Object(vals! {"ref": "x", "date": v!("2024-01-02")}),
        ],
        &Object::new(),
    )
    .await
    .unwrap();
    let cleaned = cleaned.as_object().unwrap();
    assert!(!cleaned.contains_key("ref"));
    assert!(cleaned.contains_key("date"));

    // an all-equal vals cleans to an empty dict
    let cleaned = call_value_of(
        &recs,
        "_cleanup_write_orm_values",
        &[record_ref, Value::Object(vals! {"ref": "x"})],
        &Object::new(),
    )
    .await
    .unwrap();
    assert!(cleaned.as_object().unwrap().is_empty());
}

#[tokio::test]
async fn test_record_reference_roundtrip() {
    let (_, recs) = recs_with_one();
    let reference = super::helpers::record_reference(&recs).unwrap();
    assert_eq!(reference, v!(["account.move", v!([1])]), "the reference is a [model_name, ids] pair");
    let browsed = super::helpers::record_of_reference(&recs, &reference).unwrap();
    assert_eq!(browsed, recs);
    // a malformed reference is refused
    let error = super::helpers::record_of_reference(&recs, &v!("nope")).unwrap_err();
    assert!(format!("{error}").contains("record reference"), "{error}");
}

#[tokio::test]
async fn test_disable_recursion_runs_the_body_with_the_stack() {
    // _disable_recursion (account_move.py:8006) — the body-closure port. The
    // nested usage of account_move.py:2973: default=True, target=False.
    let (env, recs) = recs_with_one();
    let container = v!({"records": 1});
    let log = Rc::new(RefCell::new(Vec::new()));

    tooling::disable_recursion(
        &recs,
        &container,
        "check_move_validity",
        v!(true),
        v!(false),
        {
            let log = Rc::clone(&log);
            let recs = recs.clone();
            let container = container.clone();
            move |outer_disabled| {
                let log = Rc::clone(&log);
                let recs = recs.clone();
                let container = container.clone();
                async move {
                    log.borrow_mut().push(format!("outer={outer_disabled}"));
                    // the nested `with self._disable_recursion(...)` of the
                    // Python code: the stack now holds the target value, so
                    // the nested body is disabled
                    tooling::disable_recursion(
                        &recs,
                        &container,
                        "check_move_validity",
                        v!(true),
                        v!(false),
                        {
                            let log = Rc::clone(&log);
                            move |inner_disabled| {
                                let log = Rc::clone(&log);
                                async move {
                                    log.borrow_mut().push(format!("inner={inner_disabled}"));
                                    Ok(())
                                }
                            }
                        },
                    )
                    .await?;
                    Ok(())
                }
            }
        },
    )
    .await
    .unwrap();

    assert_eq!(*log.borrow(), vec!["outer=false".to_string(), "inner=true".to_string()]);

    // the stack is popped back to empty
    let cache = env.cr().cache.lock().unwrap();
    let levels = cache
        .get("account_disable_recursion_stack")
        .and_then(Value::as_slice)
        .map(|levels| levels.len())
        .unwrap_or(0);
    assert_eq!(levels, 0, "the levels pushed by the context managers are popped");
}

#[tokio::test]
async fn test_disable_recursion_reads_the_context_first() {
    // the context key is checked before the stack (account_move.py:8026)
    let (_, recs) = recs_with_one();
    let recs = recs.with_context(vals! {"skip_invoice_sync": false});
    let seen = Rc::new(RefCell::new(None));

    tooling::disable_recursion(
        &recs,
        &v!({}),
        "skip_invoice_sync",
        Value::Null,
        v!(true),
        {
            let seen = Rc::clone(&seen);
            move |disabled| {
                let seen = Rc::clone(&seen);
                async move {
                    *seen.borrow_mut() = Some(disabled);
                    Ok(())
                }
            }
        },
    )
    .await
    .unwrap();

    // context value False != target True → the body runs
    assert_eq!(seen.borrow().as_ref().copied(), Some(false));
}

#[tokio::test]
async fn test_send_only_when_ready_runs_the_body_and_the_hook_check() {
    // _send_only_when_ready (account_move.py:8298) — the body-closure port.
    // `_is_ready_to_be_sent` returns true for every move here, so no move is
    // "not ready" when entering the body and the hook never runs; the body
    // still executes and its result comes back.
    let (_, recs) = recs_with_one();
    let ran = Rc::new(RefCell::new(false));
    let result = hooks::send_only_when_ready(&recs, || {
        let ran = Rc::clone(&ran);
        async move {
            *ran.borrow_mut() = true;
            Ok(42)
        }
    })
    .await
    .unwrap();
    assert!(*ran.borrow(), "the body ran");
    assert_eq!(result, 42);
}
