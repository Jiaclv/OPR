//! Tests of this unit (no database needed): the extension meta, the method
//! registration table (a constant table per the porting brief), the local
//! transcriptions of the module constants and the pure-logic methods exercised
//! on a fixture registry (`Registry::init` + `Environment::null_cursor`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::registry::Registry;
use odoo_orm::records::Records;

use super::model::AccountMove;
use super::{call_value, dumps_sorted_ascii, shorten_text, type_reverse_map};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A minimal `account.move` / `account.move.line` registry exercising the
/// methods of this unit without a database (the null cursor executes every
/// statement successfully and returns no rows).
fn fixture_env() -> (Environment, Arc<ModelClass>) {
    let mut registry = Registry::init("test_db_account_move_5", Vec::new());
    let mut class = ModelClass::new("account.move", ModelMeta::new("account.move"));
    class.fields.insert("id".into(), FieldDef::id());
    class.fields.insert("name".into(), FieldDef::char("name"));
    class.fields.insert("ref".into(), FieldDef::char("ref"));
    class.fields.insert("state".into(), FieldDef::char("state"));
    class.fields.insert("date".into(), FieldDef::date("date"));
    class.fields.insert("invoice_date".into(), FieldDef::date("invoice_date"));
    class.fields.insert("move_type".into(), FieldDef::char("move_type"));
    class.fields.insert("journal_id".into(), FieldDef::many2one("journal_id", "account.journal"));
    class.fields.insert("company_id".into(), FieldDef::many2one("company_id", "res.company"));
    class.fields.insert("currency_id".into(), FieldDef::many2one("currency_id", "res.currency"));
    class.fields.insert(
        "company_currency_id".into(),
        FieldDef::many2one("company_currency_id", "res.currency"),
    );
    class.fields.insert("line_ids".into(), FieldDef::one2many("line_ids", "account.move.line", "move_id"));
    class.fields.insert(
        "invoice_line_ids".into(),
        FieldDef::one2many("invoice_line_ids", "account.move.line", "move_id"),
    );
    class.fields.insert("tax_totals".into(), FieldDef::json("tax_totals"));
    class.fields.insert("quick_edit_mode".into(), FieldDef::boolean("quick_edit_mode"));
    class.fields.insert(
        "quick_edit_total_amount".into(),
        FieldDef::float("quick_edit_total_amount"),
    );
    class.fields.insert("posted_before".into(), FieldDef::boolean("posted_before"));
    class.fields.insert("inalterable_hash".into(), FieldDef::char("inalterable_hash"));
    class.fields.insert("amount_total".into(), FieldDef::float("amount_total"));
    // the log-access columns the field writes stamp
    class.fields.insert("create_uid".into(), FieldDef::many2one("create_uid", "res.users"));
    class.fields.insert("write_uid".into(), FieldDef::many2one("write_uid", "res.users"));
    class.fields.insert("create_date".into(), FieldDef::datetime("create_date"));
    class.fields.insert("write_date".into(), FieldDef::datetime("write_date"));
    install_base_methods(&mut class);
    // the methods of this unit, by name
    for method in AccountMove.methods() {
        let name = method.name;
        class
            .methods
            .insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
    }
    registry.set_model("account.move", Arc::new(class.clone()));

    // `account.move.line` — the fields the hash computation reads
    let mut line_class = ModelClass::new("account.move.line", ModelMeta::new("account.move.line"));
    line_class.fields.insert("id".into(), FieldDef::id());
    line_class.fields.insert("name".into(), FieldDef::char("name"));
    line_class.fields.insert("debit".into(), FieldDef::float("debit"));
    line_class.fields.insert("credit".into(), FieldDef::float("credit"));
    line_class.fields.insert("account_id".into(), FieldDef::many2one("account_id", "account.account"));
    line_class.fields.insert("partner_id".into(), FieldDef::many2one("partner_id", "res.partner"));
    line_class.fields.insert("move_id".into(), FieldDef::many2one("move_id", "account.move"));
    line_class.fields.insert(
        "matched_debit_ids".into(),
        FieldDef::many2many(
            "matched_debit_ids",
            "account.partial.reconcile",
            "account_partial_reconcile_account_move_line_rel",
            "credit_move_id",
            "debit_move_id",
        ),
    );
    line_class.fields.insert(
        "matched_credit_ids".into(),
        FieldDef::many2many(
            "matched_credit_ids",
            "account.partial.reconcile",
            "account_partial_reconcile_account_move_line_rel",
            "debit_move_id",
            "credit_move_id",
        ),
    );
    install_base_methods(&mut line_class);
    // a stand-in for account.move.line._get_integrity_hash_fields (the real
    // one belongs to unit account-mdl-account_move_line; the fixture carries
    // the Python's hash-version-1 field list)
    line_class.methods.insert(
        "_get_integrity_hash_fields".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new(
            "_get_integrity_hash_fields",
            line_integrity_hash_fields,
        )])),
    );
    registry.set_model("account.move.line", Arc::new(line_class));

    // `res.currency` — only its `rounding` field is read by `_check_total_amount`
    let mut currency_class = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
    currency_class.fields.insert("id".into(), FieldDef::id());
    currency_class.fields.insert("rounding".into(), FieldDef::float("rounding"));
    currency_class.fields.insert("create_uid".into(), FieldDef::many2one("create_uid", "res.users"));
    currency_class.fields.insert("write_uid".into(), FieldDef::many2one("write_uid", "res.users"));
    currency_class.fields.insert("create_date".into(), FieldDef::datetime("create_date"));
    currency_class.fields.insert("write_date".into(), FieldDef::datetime("write_date"));
    install_base_methods(&mut currency_class);
    registry.set_model("res.currency", Arc::new(currency_class));

    // `ir.default` — consulted by the field writes; the stub returns no
    // defaults (the base addon provides the real model)
    let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    install_base_methods(&mut ir_default);
    ir_default.methods.insert(
        "_get_model_defaults".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_get_model_defaults", empty_model_defaults)])),
    );
    registry.set_model("ir.default", Arc::new(ir_default));

    // the comodels the fixture fields navigate to
    registry.set_model(
        "account.partial.reconcile",
        Arc::new(ModelClass::new("account.partial.reconcile", ModelMeta::new("account.partial.reconcile"))),
    );
    registry.set_model("res.users", Arc::new(ModelClass::new("res.users", ModelMeta::new("res.users"))));

    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("account.move").unwrap();
    (env, class)
}

/// The BaseModel method chains (check_access, ...), like the ORM's own tests
/// install them.
fn install_base_methods(class: &mut ModelClass) {
    let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
    for method in odoo_orm::models::base_model_methods() {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for (name, methods) in chains {
        class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
    }
}

method! {
    /// The `ir.default` stub: no model defaults.
    async fn empty_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

method! {
    /// The fixture stand-in for
    /// `account.move.line._get_integrity_hash_fields` (hash version 1).
    async fn line_integrity_hash_fields(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(["debit", "credit", "account_id", "partner_id"])))
    }
}

// ---------------------------------------------------------------------------
// The ModelDef description
// ---------------------------------------------------------------------------

#[test]
fn test_meta_is_a_pure_extension() {
    let mv = AccountMove;
    assert_eq!(mv.module(), "account");
    let meta = mv.meta();
    // `_inherit = 'account.move'` without `_name`: a pure extension
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["account.move".to_string()]);
}

#[test]
fn test_defs_lists_the_extension() {
    let defs = super::model::defs();
    let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
    assert_eq!(names, vec![None]);
    let inherits: Vec<Vec<String>> = defs.iter().map(|def| def.meta().inherit.clone()).collect();
    assert_eq!(inherits, vec![vec!["account.move".to_string()]]);
}

#[test]
fn test_no_fields_declared_in_the_range() {
    // the Python lines 4577-6054 only add methods
    assert!(AccountMove.fields().is_empty());
}

#[test]
fn test_methods_are_registered_in_python_order() {
    let names: Vec<&str> = AccountMove.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            // === Quick edit (account_move.py:4578-4745) ===
            "_get_frequent_account_and_taxes",
            "_get_quick_edit_suggestions",
            "_quick_edit_mode_suggest_invoice_date",
            "_onchange_quick_edit_total_amount",
            "_onchange_quick_edit_line_ids",
            "_check_total_amount",
            // === HASH (account_move.py:4751-4967) ===
            "_get_integrity_hash_fields",
            "_get_integrity_hash_fields_and_subfields",
            "_get_move_hash_domain",
            "_is_move_restricted",
            "_hash_moves",
            "_get_chain_info",
            "_get_chains_to_hash",
            "_calculate_hashes",
            // === RECURRING ENTRIES (account_move.py:4974-5035) ===
            "_apply_delta_recurring_entries",
            "_copy_recurring_entries",
            "_get_fields_to_copy_recurring_entries",
            // === EDI (account_move.py:5042-5157) ===
            "_get_import_source_attachment",
            "_should_store_import_source_attachment",
            "_set_import_source_attachment",
            "_extend_with_attachments",
            "_create_records_from_attachments_default_create_values",
            "_get_edi_creation",
            "_disable_discount_precision",
            "_reason_cannot_decode_has_invoice_lines",
            "_post_process_link_to_purchase_order",
            // === BUSINESS METHODS (account_move.py:5163-5528) ===
            "_prepare_tax_lines_for_taxes_computation",
            "_prepare_invoice_aggregated_taxes",
            "_get_invoice_counterpart_amls_for_early_payment_discount_per_payment_term_line",
            "_get_invoice_counterpart_amls_for_early_payment_discount",
            "_affect_tax_report",
            // (account_move.py:5530)
            "_get_move_display_name",
            // === Reconciliation helpers (account_move.py:5570-5950) ===
            "_get_reconciled_amls",
            "_get_reconciled_payments",
            "_get_reconciled_statement_lines",
            "_get_reconciled_invoices",
            "_get_all_reconciled_invoice_partials",
            "_get_reconciled_invoices_partials",
            "_get_payment_term_epd_info",
            "_is_early_payment_discount_applied",
            "_get_reconciled_invoices_partials_for_receipt",
            // === Reversal (account_move.py:5952-6054) ===
            "_reverse_moves",
            "_can_be_unlinked",
            "_is_protected_by_audit_trail",
            "_get_active_accrual_domain",
            "_unlink_or_reverse",
            "_get_lines_with_wrong_partner",
        ]
    );
    // the onchange decorators of the range
    let methods = AccountMove.methods();
    let flags: Vec<(&str, Vec<&str>)> = methods
        .iter()
        .filter(|m| !m.flags.onchange.is_empty())
        .map(|m| {
            (
                m.name,
                m.flags.onchange.iter().map(String::as_str).collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        flags,
        vec![
            (
                "_quick_edit_mode_suggest_invoice_date",
                vec!["quick_edit_mode", "journal_id", "company_id"]
            ),
            ("_onchange_quick_edit_total_amount", vec!["quick_edit_total_amount", "partner_id"]),
            ("_onchange_quick_edit_line_ids", vec!["invoice_line_ids"]),
        ]
    );
    // the @api.model decorators of the range
    let model_methods: Vec<&str> = methods.iter().filter(|m| m.flags.model).map(|m| m.name).collect();
    assert_eq!(
        model_methods,
        vec![
            "_get_frequent_account_and_taxes",
            "_get_move_hash_domain",
            "_is_move_restricted",
            "_apply_delta_recurring_entries",
            "_get_import_source_attachment",
            "_post_process_link_to_purchase_order",
            "_get_invoice_counterpart_amls_for_early_payment_discount",
            "_get_active_accrual_domain",
        ]
    );
}

// ---------------------------------------------------------------------------
// The local transcriptions of the module constants
// ---------------------------------------------------------------------------

#[test]
fn test_type_reverse_map_transcription() {
    // account_move.py:67-75, the entries used by `_reverse_moves`
    assert_eq!(type_reverse_map("entry").unwrap(), "entry");
    assert_eq!(type_reverse_map("out_invoice").unwrap(), "out_refund");
    assert_eq!(type_reverse_map("out_refund").unwrap(), "out_invoice");
    assert_eq!(type_reverse_map("in_invoice").unwrap(), "in_refund");
    assert_eq!(type_reverse_map("in_refund").unwrap(), "in_invoice");
    assert_eq!(type_reverse_map("out_receipt").unwrap(), "out_refund");
    assert_eq!(type_reverse_map("in_receipt").unwrap(), "in_refund");
    // Python: `TYPE_REVERSE_MAP['nope']` raises KeyError
    assert!(type_reverse_map("nope").is_err());
}

#[test]
fn test_dumps_sorted_ascii_matches_json_dumps() {
    // json.dumps({"b": 1, "a": "é"}, sort_keys=True, ensure_ascii=True,
    //            indent=None, separators=(',', ':'))
    let object = vals! {"b": 1, "a": "é"};
    assert_eq!(dumps_sorted_ascii(&Value::Object(object)), r#"{"a":"\u00e9","b":1}"#);
    // equal dicts with different insertion orders give the same payload
    let first = vals! {"x": v!({"b": 2, "a": 1}), "keep": true};
    let second = vals! {"keep": true, "x": v!({"a": 1, "b": 2})};
    assert_eq!(dumps_sorted_ascii(&Value::Object(first)), dumps_sorted_ascii(&Value::Object(second)));
}

#[test]
fn test_shorten_text_matches_textwrap() {
    // textwrap.shorten(text, width=50) — the default placeholder ' [...]'
    // (the expected values are the real Python results)
    assert_eq!(shorten_text("INV/2024/0001", 50), "INV/2024/0001");
    let long = "a very long reference that exceeds the fifty character width for sure indeed";
    let shortened = shorten_text(long, 50);
    assert!(shortened.ends_with(" [...]"), "{shortened}");
    assert!(shortened.chars().count() <= 50, "{shortened}");
    assert_eq!(shorten_text(long, 50), "a very long reference that exceeds the fifty [...]");
}

// ---------------------------------------------------------------------------
// The pure-logic methods, on the fixture registry
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_integrity_hash_fields_versions() {
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
    // hash_version == 1
    let recs = recs.with_context(vals! {"hash_version": 1});
    let ret = recs.call("_get_integrity_hash_fields", &[], &Object::new()).await.unwrap();
    assert_eq!(call_value(ret), v!(["date", "journal_id", "company_id"]));
    // hash_version in (2, 3, 4)
    for version in [2, 3, 4] {
        let recs = recs.with_context(vals! {"hash_version": version});
        let ret = recs.call("_get_integrity_hash_fields", &[], &Object::new()).await.unwrap();
        assert_eq!(call_value(ret), v!(["name", "date", "journal_id", "company_id"]), "{version}");
    }
    // other versions: NotImplementedError
    let recs = recs.with_context(vals! {"hash_version": 5});
    let err = recs.call("_get_integrity_hash_fields", &[], &Object::new()).await.unwrap_err();
    assert!(format!("{err}").contains("hash_version=5 doesn't exist"), "{err}");
}

#[tokio::test]
async fn test_get_integrity_hash_fields_and_subfields() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, vec![Id::Db(1)]);
    let ret = recs.call("_get_integrity_hash_fields_and_subfields", &[], &Object::new()).await.unwrap();
    // MAX_HASH_VERSION = 4: the move fields + the line fields prefixed with
    // `line_ids.`
    assert_eq!(
        call_value(ret),
        v!([
            "name",
            "date",
            "journal_id",
            "company_id",
            "line_ids.debit",
            "line_ids.credit",
            "line_ids.account_id",
            "line_ids.partner_id",
        ])
    );
}

#[tokio::test]
async fn test_get_move_hash_domain() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    // default: posted & restrict_mode_hash_table
    let ret = recs.call("_get_move_hash_domain", &[], &Object::new()).await.unwrap();
    assert_eq!(
        call_value(ret),
        v!(["&", v!(["state", "=", "posted"]), v!(["restrict_mode_hash_table", "=", true])])
    );
    // force_hash: only posted — a single-condition domain keeps its wrapped
    // form (Python `list(domain)` of one condition)
    let ret = recs.call("_get_move_hash_domain", &[], &vals! {"force_hash": true}).await.unwrap();
    assert_eq!(call_value(ret), v!([v!(["state", "=", "posted"])]));
    // with a common domain: `Domain(common_domain) & Domain('state', ...)`
    let ret = recs
        .call(
            "_get_move_hash_domain",
            &[v!([v!(["journal_id", "=", 2])])],
            &vals! {"force_hash": true},
        )
        .await
        .unwrap();
    assert_eq!(
        call_value(ret),
        v!(["&", v!(["journal_id", "=", 2]), v!(["state", "=", "posted"])])
    );
}

#[tokio::test]
async fn test_apply_delta_recurring_entries() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    // the deltas of the Python dict: monthly 1, quarterly 3, yearly 12
    assert_eq!(
        call_delta(&recs, "2024-01-15", "2024-01-15", "monthly").await.unwrap(),
        "2024-02-15"
    );
    assert_eq!(
        call_delta(&recs, "2024-02-15", "2024-01-15", "quarterly").await.unwrap(),
        // delta 3 + prev_months 1: four months after the origin day
        "2024-05-15"
    );
    assert_eq!(
        call_delta(&recs, "2024-01-15", "2024-01-15", "yearly").await.unwrap(),
        "2025-01-15"
    );
    // prev_months keeps the offset between date and date_origin
    // (2024-02-15 vs 2024-01-31: prev_months = 1; monthly: 1 + 1 = 2 months
    // from the origin day, i.e. 2024-03-31 — the day is kept when possible)
    assert_eq!(
        call_delta(&recs, "2024-02-15", "2024-01-31", "monthly").await.unwrap(),
        "2024-03-31"
    );
    // an unknown period: Python `deltas[period]` raises KeyError
    let err = call_delta(&recs, "2024-01-15", "2024-01-15", "weekly").await.unwrap_err();
    assert!(format!("{err}").contains("KeyError"), "{err}");
}

/// `_apply_delta_recurring_entries(date, date_origin, period)` rendered as
/// `%Y-%m-%d`.
async fn call_delta(recs: &Records, date: &str, origin: &str, period: &str) -> OdooResult<String> {
    let ret = recs
        .call(
            "_apply_delta_recurring_entries",
            &[v!(date), v!(origin), v!(period)],
            &Object::new(),
        )
        .await?;
    let value = call_value(ret);
    let date = value
        .as_date()
        .ok_or_else(|| OdooError::internal("expected a date"))?;
    Ok(date.format("%Y-%m-%d").to_string())
}

#[tokio::test]
async fn test_get_frequent_account_and_taxes_without_partner() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    // if not partner_id: return 0, False, False
    let ret = recs
        .call(
            "_get_frequent_account_and_taxes",
            &[v!(1), Value::Bool(false), v!("out_invoice")],
            &Object::new(),
        )
        .await
        .unwrap();
    assert_eq!(call_value(ret), Value::Tuple(vec![v!(0), Value::Bool(false), Value::Bool(false)]));
}

#[tokio::test]
async fn test_check_total_amount_rounding_error() {
    // The Python docstring example: 100€ including 21% tax: base = 82.64,
    // tax = 17.35, total = 99.99 — the tax becomes 17.36 to reach 100.00.
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
    recs.set("currency_id", Value::Int(1)).await.unwrap();
    // the rounding rule of the currency, in cache
    recs.recs("currency_id").await.unwrap().set("rounding", v!(0.01)).await.unwrap();
    let tax_totals = vals! {
        "total_amount_currency": 99.99,
        "subtotals": v!([
            v!({
                "name": "Untaxed Amount",
                "tax_groups": v!([v!({"tax_amount_currency": 17.35})]),
            }),
            v!({
                "name": "Another Subtotal",
                "tax_groups": v!([v!({"tax_amount_currency": 1.0})]),
            }),
        ]),
    };
    recs.set("tax_totals", Value::Object(tax_totals)).await.unwrap();
    recs.call("_check_total_amount", &[v!(100.0)], &Object::new()).await.unwrap();
    let tax_totals = recs.get("tax_totals").await.unwrap();
    assert_eq!(
        tax_totals.get("total_amount_currency").and_then(Value::as_f64),
        Some(100.0)
    );
    let subtotals = tax_totals.get("subtotals").and_then(Value::as_slice).unwrap();
    // the Python float arithmetic: 100.0 - 99.99 == 0.010000000000000009
    let tax_amount = subtotals[0].get("tax_groups").and_then(Value::as_slice).unwrap()[0]
        .get("tax_amount_currency")
        .and_then(Value::as_f64)
        .unwrap();
    assert!((tax_amount - 17.36).abs() < 1e-9, "{tax_amount}");
    // the other subtotals are untouched
    assert_eq!(
        subtotals[1].get("tax_groups").and_then(Value::as_slice).unwrap()[0]
            .get("tax_amount_currency")
            .and_then(Value::as_f64),
        Some(1.0)
    );
}

#[tokio::test]
async fn test_check_total_amount_noops() {
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
    // without tax_totals: no-op
    recs.call("_check_total_amount", &[v!(100.0)], &Object::new()).await.unwrap();
    // without amount_total: no-op
    recs.set("tax_totals", v!({"total_amount_currency": 1.0, "subtotals": v!([])})).await.unwrap();
    recs.call("_check_total_amount", &[Value::Bool(false)], &Object::new()).await.unwrap();
    // an amount already at the total: no-op (zero rounding error)
    recs.set("currency_id", Value::Int(1)).await.unwrap();
    recs.recs("currency_id").await.unwrap().set("rounding", v!(0.01)).await.unwrap();
    recs.set("tax_totals", v!({"total_amount_currency": 100.0, "subtotals": v!([])})).await.unwrap();
    recs.call("_check_total_amount", &[v!(100.0)], &Object::new()).await.unwrap();
    let tax_totals = recs.get("tax_totals").await.unwrap();
    assert_eq!(tax_totals.get("total_amount_currency").and_then(Value::as_f64), Some(100.0));
}

#[tokio::test]
async fn test_get_active_accrual_domain() {
    use odoo_orm::domains::Domain;
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let ret = recs
        .call("_get_active_accrual_domain", &[v!("2024-06-30")], &Object::new())
        .await
        .unwrap();
    let legacy = call_value(ret);
    // the legacy polish notation of the 3-condition conjunction
    let items = legacy.as_slice().unwrap();
    assert_eq!(items.len(), 5);
    assert_eq!(items[0], v!("&"));
    assert_eq!(items[1], v!("&"));
    assert_eq!(items[2], v!(["state", "=", "posted"]));
    assert_eq!(items[3], v!(["date", "<=", "2024-06-30"]));
    assert_eq!(items[4], v!(["reversal_move_ids", "not any", v!([
        v!(["state", "!=", "cancel"]),
        v!(["date", "<=", "2024-06-30"]),
    ])]));
    // the legacy form parses back into a valid domain
    let domain = Domain::new(&legacy).unwrap();
    assert_eq!(domain.iter_conditions().len(), 3);
}

#[tokio::test]
async fn test_get_reconciled_invoices_partials_without_lines() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, vec![Id::Db(1)]);
    // no payment term lines: ([], [])
    let ret = recs.call("_get_reconciled_invoices_partials", &[], &Object::new()).await.unwrap();
    assert_eq!(
        call_value(ret),
        Value::from_vec(vec![Value::Array(Vec::new()), Value::Array(Vec::new())])
    );
}

#[tokio::test]
async fn test_get_import_source_attachment() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    // selected_file_data.get('attachment') or .get('origin_attachment')
    let ret = recs
        .call(
            "_get_import_source_attachment",
            &[v!({"attachment": v!({"name": "a.pdf"}), "origin_attachment": v!({"name": "b.pdf"})})],
            &Object::new(),
        )
        .await
        .unwrap();
    assert_eq!(call_value(ret).get("name").and_then(Value::as_str), Some("a.pdf"));
    // falls back to the origin attachment
    let ret = recs
        .call(
            "_get_import_source_attachment",
            &[v!({"origin_attachment": v!({"name": "b.pdf"})})],
            &Object::new(),
        )
        .await
        .unwrap();
    assert_eq!(call_value(ret).get("name").and_then(Value::as_str), Some("b.pdf"));
    // neither: False
    let ret = recs
        .call("_get_import_source_attachment", &[v!({})], &Object::new())
        .await
        .unwrap();
    assert_eq!(call_value(ret), Value::Bool(false));
}

#[tokio::test]
async fn test_should_store_import_source_attachment_is_true() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let ret = recs
        .call("_should_store_import_source_attachment", &[v!({})], &Object::new())
        .await
        .unwrap();
    assert_eq!(call_value(ret), Value::Bool(true));
}

#[tokio::test]
async fn test_post_process_link_to_purchase_order_is_a_pass() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let ret = recs.call("_post_process_link_to_purchase_order", &[v!([1])], &Object::new()).await.unwrap();
    assert!(matches!(ret, odoo_orm::method::Ret::None));
}

#[tokio::test]
async fn test_reason_cannot_decode_has_invoice_lines() {
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
    // without lines: None (no reason)
    let ret = recs.call("_reason_cannot_decode_has_invoice_lines", &[], &Object::new()).await.unwrap();
    assert!(matches!(ret, odoo_orm::method::Ret::None));
    // with lines (in cache): the translated reason
    let line = recs.model("account.move.line").new_record(vals! {"name": "line"}, None, None).await.unwrap();
    let _ = line;
    // [(6, 0, [1])] — Command.set([1]): the cached o2m holds one line
    recs
        .set(
            "invoice_line_ids",
            Value::from_vec(vec![Value::from_vec(vec![
                Value::Int(Command::Set.code()),
                Value::Int(0),
                Value::from_vec(vec![Value::Int(1)]),
            ])]),
        )
        .await
        .unwrap();
    let ret = recs.call("_reason_cannot_decode_has_invoice_lines", &[], &Object::new()).await.unwrap();
    assert_eq!(call_value(ret), v!("The invoice already contains lines."));
}
