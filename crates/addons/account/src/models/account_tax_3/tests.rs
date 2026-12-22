//! Tests of this unit (no database needed): the extension meta, the method
//! registration table, the target-factor distribution (the core pure
//! helpers), the base-line preparation, the grouping keys, the document
//! aggregation and the tax-details rounding / tax totals summary exercised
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
use odoo_tools::float_utils::{float_is_zero, float_round, RoundingMethod};

use super::{call_value, model::AccountTax};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A minimal registry exercising the methods of this unit without a database
/// (the null cursor executes every statement successfully and returns no
/// rows; the values the methods read are set into the cache by the tests).
pub(crate) fn fixture_env() -> (Environment, Arc<ModelClass>) {
    let mut registry = Registry::init("test_db_account_tax_3", Vec::new());

    // `account.tax` — the model this unit extends
    let mut class = ModelClass::new("account.tax", ModelMeta::new("account.tax"));
    class.fields.insert("id".into(), FieldDef::id());
    class.fields.insert("name".into(), FieldDef::char("name"));
    class.fields.insert("amount_type".into(), FieldDef::char("amount_type"));
    class.fields.insert("amount".into(), FieldDef::float("amount"));
    class.fields.insert("analytic".into(), FieldDef::boolean("analytic"));
    class.fields.insert("include_base_amount".into(), FieldDef::boolean("include_base_amount"));
    class.fields.insert("is_base_affected".into(), FieldDef::boolean("is_base_affected"));
    class.fields.insert("tax_exigibility".into(), FieldDef::char("tax_exigibility"));
    class.fields.insert("tax_group_id".into(), FieldDef::many2one("tax_group_id", "account.tax.group"));
    class.fields.insert(
        "invoice_repartition_line_ids".into(),
        FieldDef::one2many("invoice_repartition_line_ids", "account.tax.repartition.line", "tax_id"),
    );
    class.fields.insert(
        "refund_repartition_line_ids".into(),
        FieldDef::one2many("refund_repartition_line_ids", "account.tax.repartition.line", "tax_id"),
    );
    // the log-access columns the field writes stamp
    install_log_access_fields(&mut class);
    install_base_methods(&mut class);
    // the methods of this unit, by name
    for method in AccountTax.methods() {
        let name = method.name;
        class
            .methods
            .insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
    }
    // stand-ins for the sibling-unit methods this unit dispatches to:
    // `_turn_base_line_is_refund_flag_off` (account_tax.py:1512, unit
    // account-mdl-account_tax_2) and `_import_base_line_extra_tax_data`
    // (account_tax.py:1434, same unit) — the tests exercise the dispatch
    // shapes, so the stand-ins echo their input (the real import of an empty
    // `extra_tax_data` is `{}` in Python).
    class.methods.insert(
        "_turn_base_line_is_refund_flag_off".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_turn_base_line_is_refund_flag_off", turn_line_off_stub)])),
    );
    class.methods.insert(
        "_import_base_line_extra_tax_data".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_import_base_line_extra_tax_data", import_extra_tax_data_stub)])),
    );
    // A stand-in for `_get_tax_details` (account_tax.py:1142, unit
    // account-mdl-account_tax_2) reduced to what `_add_tax_details_in_base_line`
    // exercises: one price-excluded percent tax of 23%.
    class.methods.insert(
        "_get_tax_details".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_get_tax_details", get_tax_details_stub)])),
    );
    install_class(&mut registry, class);

    // `account.move.line` — the model the recordset `record` values of the
    // base-line preparation are browsed on
    let mut line_class = ModelClass::new("account.move.line", ModelMeta::new("account.move.line"));
    line_class.fields.insert("id".into(), FieldDef::id());
    line_class.fields.insert("product_id".into(), FieldDef::many2one("product_id", "product.product"));
    line_class.fields.insert("product_uom_id".into(), FieldDef::many2one("product_uom_id", "uom.uom"));
    line_class.fields.insert("tax_ids".into(), FieldDef::many2many("tax_ids", "account.tax", "r", "a", "b"));
    line_class.fields.insert("price_unit".into(), FieldDef::float("price_unit"));
    line_class.fields.insert("quantity".into(), FieldDef::float("quantity"));
    line_class.fields.insert("discount".into(), FieldDef::float("discount"));
    line_class.fields.insert("currency_id".into(), FieldDef::many2one("currency_id", "res.currency"));
    line_class.fields.insert(
        "company_currency_id".into(),
        FieldDef::many2one("company_currency_id", "res.currency"),
    );
    line_class.fields.insert("company_id".into(), FieldDef::many2one("company_id", "res.company"));
    line_class.fields.insert("partner_id".into(), FieldDef::many2one("partner_id", "res.partner"));
    line_class.fields.insert("account_id".into(), FieldDef::many2one("account_id", "account.account"));
    line_class.fields.insert("document_tax_mode".into(), FieldDef::char("document_tax_mode"));
    line_class.fields.insert("is_refund".into(), FieldDef::boolean("is_refund"));
    line_class.fields.insert("rate".into(), FieldDef::float("rate"));
    line_class.fields.insert("sign".into(), FieldDef::float("sign"));
    line_class.fields.insert("analytic_distribution".into(), FieldDef::json("analytic_distribution"));
    install_log_access_fields(&mut line_class);
    install_base_methods(&mut line_class);
    install_class(&mut registry, line_class);

    // `res.currency` — `round` / `is_zero` / the two rounding fields
    let mut currency_class = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
    currency_class.fields.insert("id".into(), FieldDef::id());
    currency_class.fields.insert("name".into(), FieldDef::char("name"));
    currency_class.fields.insert("rounding".into(), FieldDef::float("rounding"));
    currency_class.fields.insert("decimal_places".into(), FieldDef::integer("decimal_places"));
    install_log_access_fields(&mut currency_class);
    install_base_methods(&mut currency_class);
    currency_class.methods.insert(
        "round".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("round", currency_round_stub)])),
    );
    currency_class.methods.insert(
        "is_zero".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("is_zero", currency_is_zero_stub)])),
    );
    install_class(&mut registry, currency_class);

    // `res.company`
    let mut company_class = ModelClass::new("res.company", ModelMeta::new("res.company"));
    company_class.fields.insert("id".into(), FieldDef::id());
    company_class.fields.insert("name".into(), FieldDef::char("name"));
    company_class.fields.insert("currency_id".into(), FieldDef::many2one("currency_id", "res.currency"));
    company_class.fields.insert(
        "tax_calculation_rounding_method".into(),
        FieldDef::char("tax_calculation_rounding_method"),
    );
    install_log_access_fields(&mut company_class);
    install_base_methods(&mut company_class);
    install_class(&mut registry, company_class);

    // `account.tax.group`
    let mut group_class = ModelClass::new("account.tax.group", ModelMeta::new("account.tax.group"));
    group_class.fields.insert("id".into(), FieldDef::id());
    group_class.fields.insert("name".into(), FieldDef::char("name"));
    group_class.fields.insert("sequence".into(), FieldDef::integer("sequence"));
    group_class.fields.insert("preceding_subtotal".into(), FieldDef::char("preceding_subtotal"));
    group_class.fields.insert("pos_receipt_label".into(), FieldDef::char("pos_receipt_label"));
    install_log_access_fields(&mut group_class);
    install_base_methods(&mut group_class);
    install_class(&mut registry, group_class);

    // `account.tax.repartition.line`
    let mut rep_class = ModelClass::new("account.tax.repartition.line", ModelMeta::new("account.tax.repartition.line"));
    rep_class.fields.insert("id".into(), FieldDef::id());
    rep_class.fields.insert("tax_id".into(), FieldDef::many2one("tax_id", "account.tax"));
    rep_class.fields.insert("repartition_type".into(), FieldDef::char("repartition_type"));
    rep_class.fields.insert("document_type".into(), FieldDef::char("document_type"));
    rep_class.fields.insert("account_id".into(), FieldDef::many2one("account_id", "account.account"));
    rep_class.fields.insert("factor".into(), FieldDef::float("factor"));
    rep_class.fields.insert("use_in_tax_closing".into(), FieldDef::boolean("use_in_tax_closing"));
    rep_class.fields.insert("tag_ids".into(), FieldDef::many2many("tag_ids", "account.account.tag", "r", "a", "b"));
    install_log_access_fields(&mut rep_class);
    install_base_methods(&mut rep_class);
    rep_class.methods.insert(
        "_get_aml_target_tax_account".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_get_aml_target_tax_account", aml_target_account_stub)])),
    );
    install_class(&mut registry, rep_class);

    // `account.cash.rounding`
    let mut cash_class = ModelClass::new("account.cash.rounding", ModelMeta::new("account.cash.rounding"));
    cash_class.fields.insert("id".into(), FieldDef::id());
    cash_class.fields.insert("strategy".into(), FieldDef::char("strategy"));
    cash_class.fields.insert("rounding".into(), FieldDef::float("rounding"));
    cash_class.fields.insert("rounding_method".into(), FieldDef::char("rounding_method"));
    install_log_access_fields(&mut cash_class);
    install_base_methods(&mut cash_class);
    install_class(&mut registry, cash_class);

    // the comodels the fixture fields navigate to
    for model in [
        "product.product",
        "uom.uom",
        "account.account",
        "account.account.tag",
        "res.partner",
        "res.users",
    ] {
        let mut comodel = ModelClass::new(model, ModelMeta::new(model));
        comodel.fields.insert("id".into(), FieldDef::id());
        if model == "product.product" {
            comodel.fields.insert(
                "account_tag_ids".into(),
                FieldDef::many2many("account_tag_ids", "account.account.tag", "r", "a", "b"),
            );
        }
        install_log_access_fields(&mut comodel);
        install_base_methods(&mut comodel);
        install_class(&mut registry, comodel);
    }

    // `ir.default` — consulted by the field writes; the stub returns no
    // defaults (the base addon provides the real model)
    let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    install_base_methods(&mut ir_default);
    ir_default.methods.insert(
        "_get_model_defaults".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_get_model_defaults", empty_model_defaults)])),
    );
    install_class(&mut registry, ir_default);

    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("account.tax").unwrap();
    (env, class)
}

/// The log-access columns the field writes stamp.
fn install_log_access_fields(class: &mut ModelClass) {
    class.fields.insert("create_uid".into(), FieldDef::many2one("create_uid", "res.users"));
    class.fields.insert("write_uid".into(), FieldDef::many2one("write_uid", "res.users"));
    class.fields.insert("create_date".into(), FieldDef::datetime("create_date"));
    class.fields.insert("write_date".into(), FieldDef::datetime("write_date"));
}

/// Finish a fixture class the way the registry setup does: run the per-field
/// setup (the cache keys the values by `(model, field)`, so a fixture without
/// it would make the same-named fields of two models collide) and register
/// the class.
fn install_class(registry: &mut Registry, mut class: ModelClass) -> Arc<ModelClass> {
    let model = class.name.clone();
    let mut fields = std::mem::take(&mut class.fields);
    for (name, field) in fields.iter_mut() {
        field.setup_attrs(&model, name);
    }
    class.fields = fields;
    let arc = Arc::new(class);
    registry.set_model(&model, Arc::clone(&arc));
    arc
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

// ---------------------------------------------------------------------------
// The fixture stand-ins of the sibling-unit methods
// ---------------------------------------------------------------------------

method! {
    /// The `ir.default` stub: no model defaults.
    async fn empty_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

method! {
    /// The `_turn_base_line_is_refund_flag_off` stand-in: echo the line back
    /// (the dispatch shape is what the test verifies; the real reversal
    /// belongs to unit account-mdl-account_tax_2).
    async fn turn_line_off_stub(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(args.first().cloned().unwrap_or(Value::Bool(false))))
    }
}

method! {
    /// The `_import_base_line_extra_tax_data` stand-in: `{}` — what Python's
    /// real import returns for an empty `extra_tax_data`.
    async fn import_extra_tax_data_stub(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

method! {
    /// The `_get_tax_details` stand-in (account_tax.py:1142, unit
    /// account-mdl-account_tax_2), reduced to one price-excluded percent tax
    /// of 23%: `raw_base = quantity * price_unit` (rounded per line when
    /// asked), `tax_amount = 23%` of it.
    async fn get_tax_details_stub(recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let price_unit = kwargs.get("price_unit").and_then(Value::as_f64).unwrap_or(0.0);
        let quantity = kwargs.get("quantity").and_then(Value::as_f64).unwrap_or(0.0);
        let precision_rounding = kwargs.get("precision_rounding").and_then(Value::as_f64).unwrap_or(0.01);
        let rounding_method = kwargs.get("rounding_method").and_then(Value::as_str).unwrap_or("round_per_line");
        let _ = recs;
        let mut raw_base = quantity * price_unit;
        if rounding_method == "round_per_line" {
            raw_base = float_round(raw_base, None, Some(precision_rounding), RoundingMethod::HalfUp)?;
        }
        let tax_amount = raw_base * 0.23;
        let taxes_data = vals! {
            "tax": Value::Int(1),
            "taxes": Value::Array(Vec::new()),
            "group": Value::Bool(false),
            "batch": Value::Array(vec![Value::Int(1)]),
            "tax_amount": Value::from(tax_amount),
            "price_include": Value::Bool(false),
            "original_price_include": Value::Bool(false),
            "base_amount": Value::from(raw_base),
            "is_reverse_charge": Value::Bool(false),
        };
        Ok(Ret::Value(v!({
            "total_excluded": Value::from(raw_base),
            "total_included": Value::from(raw_base + tax_amount),
            "taxes_data": Value::Array(vec![Value::Object(taxes_data)]),
        })))
    }
}

method! {
    /// The `res.currency.round` of the base port: `float_round(amount,
    /// precision_rounding=self.rounding)` (HALF-UP).
    async fn currency_round_stub(recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let amount = args.first().and_then(Value::as_f64).unwrap_or(0.0);
        let rounding = recs.get("rounding").await?.to_f64().unwrap_or(0.01);
        let rounded = float_round(amount, None, Some(rounding), RoundingMethod::HalfUp)?;
        Ok(Ret::Value(Value::from(rounded)))
    }
}

method! {
    /// The `res.currency.is_zero` of the base port.
    async fn currency_is_zero_stub(recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let amount = args.first().and_then(Value::as_f64).unwrap_or(0.0);
        let rounding = recs.get("rounding").await?.to_f64().unwrap_or(0.01);
        Ok(Ret::Value(Value::from(float_is_zero(amount, None, Some(rounding))?)))
    }
}

method! {
    /// The `account.tax.repartition.line._get_aml_target_tax_account` of the
    /// defining-class part (account_tax.py:5304): the transition account for
    /// an on-payment tax, the account otherwise — reduced to the account.
    async fn aml_target_account_stub(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Records(recs.recs("account_id").await?))
    }
}

// ---------------------------------------------------------------------------
// The ModelDef description
// ---------------------------------------------------------------------------

#[test]
fn test_meta_is_a_pure_extension() {
    let tax = AccountTax;
    assert_eq!(tax.module(), "account");
    let meta = tax.meta();
    // `_inherit = 'account.tax'` without `_name`: a pure extension
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["account.tax".to_string()]);
}

#[test]
fn test_defs_lists_the_extension() {
    let defs = super::model::defs();
    let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
    assert_eq!(names, vec![None]);
    let inherits: Vec<Vec<String>> = defs.iter().map(|def| def.meta().inherit.clone()).collect();
    assert_eq!(inherits, vec![vec!["account.tax".to_string()]]);
}

#[test]
fn test_no_fields_declared_in_the_range() {
    // the Python lines 1551-3053 only add methods
    assert!(AccountTax.fields().is_empty());
}

#[test]
fn test_methods_are_registered_in_python_order() {
    let names: Vec<&str> = AccountTax.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            // === BASE LINES (account_tax.py:1552-1745) ===
            "_turn_base_lines_is_refund_flag_off",
            "_get_base_line_field_value_from_record",
            "_prepare_base_line_for_taxes_computation",
            "_prepare_tax_line_for_taxes_computation",
            // === TAX DETAILS (account_tax.py:1748-1833) ===
            "_add_tax_details_in_base_line",
            "_add_tax_details_in_base_lines",
            // === ROUNDING (account_tax.py:1836-2332) ===
            "_normalize_target_factors",
            "_distribute_delta_amount_smoothly",
            "_round_tax_details_tax_amounts",
            "_round_tax_details_base_lines",
            "_round_tax_details_tax_amounts_from_tax_lines",
            "_round_base_lines_tax_details",
            // === GROUPING KEYS (account_tax.py:2335-2404) ===
            "_prepare_base_line_grouping_key",
            "_prepare_base_line_tax_repartition_grouping_key",
            "_prepare_tax_line_repartition_grouping_key",
            // === ACCOUNTING DATA (account_tax.py:2407-2553) ===
            "_add_accounting_data_to_base_line_tax_details",
            "_add_accounting_data_in_base_lines_tax_details",
            // === AGGREGATOR (account_tax.py:2560-2758) ===
            "_aggregate_base_line_tax_details",
            "_aggregate_base_lines_tax_details",
            "_aggregate_base_lines_aggregated_values",
            // === TAX TOTALS SUMMARY (account_tax.py:2765-3053) ===
            "_get_tax_totals_summary",
        ]
    );
    // every method of the range is `@api.model`
    let non_model: Vec<&str> = AccountTax
        .methods()
        .iter()
        .filter(|m| !m.flags.model)
        .map(|m| m.name)
        .collect();
    assert!(non_model.is_empty(), "{non_model:?}");
}

// ---------------------------------------------------------------------------
// `_normalize_target_factors` / `_distribute_delta_amount_smoothly`
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_normalize_target_factors_sums_to_one() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let ret = recs
        .call(
            "_normalize_target_factors",
            &[v!([v!({"factor": 0.4}), v!({"factor": 0.3}), v!({"factor": 0.3})])],
            &Object::new(),
        )
        .await
        .unwrap();
    let value = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    assert_eq!(value.get("sum_of_factors").and_then(Value::as_f64), Some(1.0));
    assert_eq!(value.get("plus_sum_of_factors").and_then(Value::as_f64), Some(1.0));
    assert_eq!(value.get("neg_sum_of_factors").and_then(Value::as_f64), Some(0.0));
    let pairs = |items: &[(i64, f64)]| {
        Value::from_vec(items.iter().map(|(i, f)| v!([*i, *f])).collect::<Vec<_>>())
    };
    assert_eq!(
        value.get("plus_factors").cloned().unwrap_or(Value::Bool(false)),
        pairs(&[(0, 0.4), (1, 0.3), (2, 0.3)])
    );
    assert_eq!(value.get("neg_factors").cloned().unwrap_or(Value::Bool(false)), v!([]));
}

#[tokio::test]
async fn test_normalize_target_factors_with_negatives() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    // allow_negative_factors=True: [0.4, -0.1] → plus [(0, 1.0)], neg [(1, -1.0)]
    let ret = recs
        .call(
            "_normalize_target_factors",
            &[v!([v!({"factor": 0.4}), v!({"factor": -0.1})])],
            &vals! {"allow_negative_factors": true},
        )
        .await
        .unwrap();
    let value = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    // Python's float sum of [0.4, -0.1]
    assert_eq!(value.get("sum_of_factors").and_then(Value::as_f64), Some(0.4 + -0.1));
    assert_eq!(value.get("plus_sum_of_factors").and_then(Value::as_f64), Some(0.4));
    assert_eq!(value.get("neg_sum_of_factors").and_then(Value::as_f64), Some(0.1));
    let pairs = |items: &[(i64, f64)]| {
        Value::from_vec(items.iter().map(|(i, f)| v!([*i, *f])).collect::<Vec<_>>())
    };
    assert_eq!(
        value.get("plus_factors").cloned().unwrap_or(Value::Bool(false)),
        pairs(&[(0, 1.0)])
    );
    assert_eq!(
        value.get("neg_factors").cloned().unwrap_or(Value::Bool(false)),
        pairs(&[(1, -1.0)])
    );
    // without allow_negative_factors, the sign is dropped (`abs`)
    let ret = recs
        .call(
            "_normalize_target_factors",
            &[v!([v!({"factor": -0.1})])],
            &Object::new(),
        )
        .await
        .unwrap();
    let value = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    assert_eq!(
        value.get("plus_factors").cloned().unwrap_or(Value::Bool(false)),
        Value::from_vec(vec![v!([0, 1.0])])
    );
}

#[tokio::test]
async fn test_distribute_delta_amount_smoothly_docstring_example() {
    // The Python docstring example: delta_amount = 0.03, precision_digits 3,
    // factors 0.4 / 0.3 / 0.3 → [0.012, 0.009, 0.009]
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let ret = recs
        .call(
            "_distribute_delta_amount_smoothly",
            &[v!(3), v!(0.03), v!([v!({"factor": 0.4}), v!({"factor": 0.3}), v!({"factor": 0.3})])],
            &Object::new(),
        )
        .await
        .unwrap();
    let value = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let amounts: Vec<f64> = value
        .as_slice()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert_eq!(amounts.len(), 3);
    assert!((amounts[0] - 0.012).abs() < 1e-12, "{amounts:?}");
    assert!((amounts[1] - 0.009).abs() < 1e-12, "{amounts:?}");
    assert!((amounts[2] - 0.009).abs() < 1e-12, "{amounts:?}");
    // the distributed amounts sum back to the delta
    let total: f64 = amounts.iter().sum();
    assert!((total - 0.03).abs() < 1e-12, "{total}");
}

#[tokio::test]
async fn test_distribute_delta_amount_smoothly_edge_cases() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    // no target factors: an empty list
    let ret = recs
        .call("_distribute_delta_amount_smoothly", &[v!(2), v!(0.03), v!([])], &Object::new())
        .await
        .unwrap();
    assert_eq!(match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    }, v!([]));
    // a delta that is zero at the precision: nothing to distribute
    let ret = recs
        .call(
            "_distribute_delta_amount_smoothly",
            &[v!(2), v!(0.001), v!([v!({"factor": 1.0}), v!({"factor": 1.0})])],
            &Object::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        match ret {
            Ret::Value(value) => value,
            _ => panic!("expected a value"),
        },
        v!([0.0, 0.0])
    );
    // a negative delta of one cent on two equal factors: the tie of
    // `round(0.5)` goes to the even neighbour (0), so the residual cent is
    // given to the first factor
    let ret = recs
        .call(
            "_distribute_delta_amount_smoothly",
            &[v!(2), v!(-0.01), v!([v!({"factor": 5.0}), v!({"factor": 5.0})])],
            &Object::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        match ret {
            Ret::Value(value) => value,
            _ => panic!("expected a value"),
        },
        v!([-0.01, 0.0])
    );
    // a bigger delta is split by the weights: 3 cents on 2 equal factors
    let ret = recs
        .call(
            "_distribute_delta_amount_smoothly",
            &[v!(2), v!(0.03), v!([v!({"factor": 5.0}), v!({"factor": 5.0})])],
            &Object::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        match ret {
            Ret::Value(value) => value,
            _ => panic!("expected a value"),
        },
        v!([0.02, 0.01])
    );
}

// ---------------------------------------------------------------------------
// The grouping keys
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_prepare_base_line_grouping_key() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let base_line = vals! {
        "partner_id": Value::Int(7),
        "currency_id": Value::Int(2),
        "analytic_distribution": v!({"dept": 100.0}),
        "account_id": Value::Int(3),
        "tax_ids": v!([5, 8]),
    };
    let ret = recs
        .call("_prepare_base_line_grouping_key", &[Value::Object(base_line)], &Object::new())
        .await
        .unwrap();
    let key = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    assert_eq!(key.get("partner_id"), Some(&Value::Int(7)));
    assert_eq!(key.get("currency_id"), Some(&Value::Int(2)));
    assert_eq!(key.get("account_id"), Some(&Value::Int(3)));
    assert_eq!(key.get("analytic_distribution"), Some(&v!({"dept": 100.0})));
    // `tax_ids: [Command.set(base_line['tax_ids'].ids)]` — (6, 0, [5, 8])
    let tax_ids = key.get("tax_ids").and_then(Value::as_slice).unwrap();
    assert_eq!(tax_ids.len(), 1);
    assert_eq!(
        tax_ids[0],
        Value::Tuple(vec![Value::Int(6), Value::Int(0), v!([5, 8])])
    );
}

#[tokio::test]
async fn test_prepare_base_line_tax_repartition_grouping_key() {
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class.clone(), ());
    // tax 1: analytic False; rep 11: use_in_tax_closing True → the analytic
    // distribution is dropped (`False`)
    let tax = recs.model("account.tax").browse(vec![Id::Db(1)]);
    tax.set("analytic", Value::Bool(false)).await.unwrap();
    let rep = recs
        .model("account.tax.repartition.line")
        .browse(vec![Id::Db(11)]);
    rep.set("use_in_tax_closing", Value::Bool(true)).await.unwrap();
    rep.set("account_id", Value::Int(9)).await.unwrap();
    let base_line = vals! {
        "partner_id": Value::Int(7),
        "currency_id": Value::Int(2),
        "analytic_distribution": v!({"dept": 100.0}),
        "account_id": Value::Int(3),
        "tax_ids": v!([5]),
    };
    let base_line_grouping_key = call_value(
        recs
            .call("_prepare_base_line_grouping_key", &[Value::Object(base_line.clone())], &Object::new())
            .await
            .unwrap(),
    );
    let tax_data = vals! {
        "tax": Value::Int(1),
        "group": Value::Int(4),
        "taxes": v!([2, 3]),
    };
    let tax_rep_data = vals! {
        "tax_rep": Value::Int(11),
        "account": Value::Int(9),
        "taxes": v!([2, 3]),
        "tax_tags": v!([12]),
    };
    let ret = recs
        .call(
            "_prepare_base_line_tax_repartition_grouping_key",
            &[
                Value::Object(base_line.clone()),
                base_line_grouping_key.clone(),
                Value::Object(tax_data.clone()),
                Value::Object(tax_rep_data.clone()),
            ],
            &Object::new(),
        )
        .await
        .unwrap();
    let key = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    assert_eq!(key.get("tax_repartition_line_id"), Some(&Value::Int(11)));
    assert_eq!(key.get("partner_id"), Some(&Value::Int(7)));
    assert_eq!(key.get("currency_id"), Some(&Value::Int(2)));
    assert_eq!(key.get("group_tax_id"), Some(&Value::Int(4)));
    // `tax.analytic or not tax_rep.use_in_tax_closing` is False → False
    assert_eq!(key.get("analytic_distribution"), Some(&Value::Bool(false)));
    // `tax_rep_data['account'].id or base_line_grouping_key['account_id']`
    assert_eq!(key.get("account_id"), Some(&Value::Int(9)));
    let tax_ids = key.get("tax_ids").and_then(Value::as_slice).unwrap();
    assert_eq!(tax_ids[0], Value::Tuple(vec![Value::Int(6), Value::Int(0), v!([2, 3])]));
    let tag_ids = key.get("tax_tag_ids").and_then(Value::as_slice).unwrap();
    assert_eq!(tag_ids[0], Value::Tuple(vec![Value::Int(6), Value::Int(0), v!([12])]));
    assert_eq!(key.get("__keep_zero_line"), Some(&Value::Bool(false)));

    // an analytic tax keeps the distribution
    tax.set("analytic", Value::Bool(true)).await.unwrap();
    let ret = recs
        .call(
            "_prepare_base_line_tax_repartition_grouping_key",
            &[
                Value::Object(base_line),
                base_line_grouping_key,
                Value::Object(tax_data),
                Value::Object(tax_rep_data),
            ],
            &Object::new(),
        )
        .await
        .unwrap();
    let key = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    assert_eq!(key.get("analytic_distribution"), Some(&v!({"dept": 100.0})));
}

#[tokio::test]
async fn test_prepare_tax_line_repartition_grouping_key() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let tax_line = vals! {
        "tax_repartition_line_id": Value::Int(11),
        "partner_id": Value::Int(7),
        "currency_id": Value::Int(2),
        "group_tax_id": Value::Bool(false),
        "analytic_distribution": Value::Bool(false),
        "account_id": Value::Int(3),
        "tax_ids": v!([5]),
        "tax_tag_ids": v!([12, 13]),
    };
    let ret = recs
        .call("_prepare_tax_line_repartition_grouping_key", &[Value::Object(tax_line)], &Object::new())
        .await
        .unwrap();
    let key = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    assert_eq!(key.get("tax_repartition_line_id"), Some(&Value::Int(11)));
    assert_eq!(key.get("partner_id"), Some(&Value::Int(7)));
    assert_eq!(key.get("currency_id"), Some(&Value::Int(2)));
    assert_eq!(key.get("group_tax_id"), Some(&Value::Bool(false)));
    assert_eq!(key.get("account_id"), Some(&Value::Int(3)));
    let tag_ids = key.get("tax_tag_ids").and_then(Value::as_slice).unwrap();
    assert_eq!(tag_ids[0], Value::Tuple(vec![Value::Int(6), Value::Int(0), v!([12, 13])]));
}

// ---------------------------------------------------------------------------
// `_aggregate_base_lines_aggregated_values`
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_aggregate_base_lines_aggregated_values() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    // The dynamic payload of `_aggregate_base_lines_tax_details`: a list of
    // `[base_line, {grouping_key_json: values}]` pairs, two lines sharing one
    // grouping key and one line with its own.
    let line_one = vals! {"currency_id": Value::Int(1), "rate": Value::from(1.0)};
    let line_two = vals! {"currency_id": Value::Int(1), "rate": Value::from(1.0)};
    let values_one = vals! {
        "grouping_key": v!({"tax": 1}),
        "base_amount": Value::from(10.0),
        "base_amount_currency": Value::from(10.0),
        "raw_base_amount": Value::from(10.1),
        "raw_base_amount_currency": Value::from(10.1),
        "target_base_amount": Value::from(10.1),
        "target_base_amount_currency": Value::from(10.1),
        "tax_amount": Value::from(2.3),
        "tax_amount_currency": Value::from(2.3),
        "raw_tax_amount": Value::from(2.31),
        "raw_tax_amount_currency": Value::from(2.31),
        "target_tax_amount": Value::from(2.31),
        "target_tax_amount_currency": Value::from(2.31),
        "total_excluded": Value::from(10.0),
        "total_excluded_currency": Value::from(10.0),
        "raw_total_excluded": Value::from(10.1),
        "raw_total_excluded_currency": Value::from(10.1),
        "target_total_excluded": Value::from(10.1),
        "target_total_excluded_currency": Value::from(10.1),
        "taxes_data": v!([]),
    };
    let mut values_two = values_one.clone();
    values_two.insert("grouping_key".to_string(), v!({"tax": 1}));
    values_two.insert("base_amount".to_string(), Value::from(1.0));
    values_two.insert("tax_amount_currency".to_string(), Value::from(0.2));
    let mut values_other = vals! {
        "grouping_key": v!({"tax": 2}),
        "base_amount": Value::from(7.0),
        "base_amount_currency": Value::from(7.0),
        "raw_base_amount": Value::from(7.0),
        "raw_base_amount_currency": Value::from(7.0),
        "target_base_amount": Value::from(7.0),
        "target_base_amount_currency": Value::from(7.0),
        "tax_amount": Value::from(1.61),
        "tax_amount_currency": Value::from(1.61),
        "raw_tax_amount": Value::from(1.61),
        "raw_tax_amount_currency": Value::from(1.61),
        "target_tax_amount": Value::from(1.61),
        "target_tax_amount_currency": Value::from(1.61),
        "total_excluded": Value::from(7.0),
        "total_excluded_currency": Value::from(7.0),
        "raw_total_excluded": Value::from(7.0),
        "raw_total_excluded_currency": Value::from(7.0),
        "target_total_excluded": Value::from(7.0),
        "target_total_excluded_currency": Value::from(7.0),
        "taxes_data": v!([]),
    };
    // fill the remaining float fields of the second/third entries
    for field in [
        "base_amount_currency", "raw_base_amount", "raw_base_amount_currency",
        "target_base_amount", "target_base_amount_currency",
        "tax_amount", "raw_tax_amount", "raw_tax_amount_currency",
        "target_tax_amount", "target_tax_amount_currency",
        "total_excluded", "raw_total_excluded", "raw_total_excluded_currency",
        "target_total_excluded", "target_total_excluded_currency",
    ] {
        if !values_two.contains_key(field) {
            values_two.insert(field.to_string(), Value::from(0.0));
        }
        if !values_other.contains_key(field) {
            values_other.insert(field.to_string(), Value::from(0.0));
        }
    }
    let payload = v!([
        Value::Tuple(vec![Value::Object(line_one.clone()), v!({"{\"tax\":1}": Value::Object(values_one.clone())})]),
        Value::Tuple(vec![Value::Object(line_two.clone()), v!({
            "{\"tax\":1}": Value::Object(values_two.clone()),
            "{\"tax\":2}": Value::Object(values_other.clone()),
        })]),
    ]);
    let ret = recs
        .call("_aggregate_base_lines_aggregated_values", &[payload], &Object::new())
        .await
        .unwrap();
    let result = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let entries = result.as_object().unwrap();
    assert_eq!(entries.len(), 2);
    let shared = entries.get(r#"{"tax":1}"#).unwrap();
    // the two lines summed: base 10 + 1, tax currency 2.3 + 0.2
    assert_eq!(shared.get("base_amount").and_then(Value::as_f64), Some(11.0));
    assert_eq!(shared.get("tax_amount_currency").and_then(Value::as_f64), Some(2.5));
    assert_eq!(shared.get("grouping_key"), Some(&v!({"tax": 1})));
    // `base_line_x_taxes_data`: one pair per line
    let pairs = shared.get("base_line_x_taxes_data").and_then(Value::as_slice).unwrap();
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].idx(0), Some(&Value::Object(line_one)));
    assert_eq!(pairs[1].idx(0), Some(&Value::Object(line_two)));
    // the other grouping keeps its single entry
    let other = entries.get(r#"{"tax":2}"#).unwrap();
    assert_eq!(other.get("base_amount").and_then(Value::as_f64), Some(7.0));
    assert_eq!(
        other.get("base_line_x_taxes_data").and_then(Value::as_slice).map(|pairs| pairs.len()),
        Some(1)
    );
}

// ---------------------------------------------------------------------------
// `_add_tax_details_in_base_line`
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_add_tax_details_in_base_line_rate_and_rounding() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let company = recs.model("res.company").browse(vec![Id::Db(1)]);
    company.set("currency_id", Value::Int(1)).await.unwrap();
    company.set("tax_calculation_rounding_method", v!("round_globally")).await.unwrap();
    let company_currency = company.recs("currency_id").await.unwrap();
    company_currency.set("rounding", v!(0.01)).await.unwrap();
    company_currency.set("decimal_places", v!(2)).await.unwrap();

    // rate 2: the raw currency amounts are halved into the local ones
    let base_line = vals! {
        "price_unit": Value::from(100.0),
        "discount": Value::from(0.0),
        "quantity": Value::from(2.0),
        "tax_ids": v!([1]),
        "currency_id": Value::Int(1),
        "rate": Value::from(2.0),
        "special_mode": Value::Bool(false),
        "special_type": Value::Bool(false),
        "document_tax_mode": Value::Bool(false),
        "filter_tax_function": Value::Null,
    };
    let ret = recs
        .call(
            "_add_tax_details_in_base_line",
            &[Value::Object(base_line.clone()), Value::Int(1)],
            &Object::new(),
        )
        .await
        .unwrap();
    let line = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let tax_details = line.get("tax_details").and_then(Value::as_object).unwrap();
    // raw_base = 2.0 * 100.0 = 200.0; tax = 23% = 46.0; rate 2 halves them
    assert_eq!(tax_details.get("raw_total_excluded_currency").and_then(Value::as_f64), Some(200.0));
    assert_eq!(tax_details.get("raw_total_excluded").and_then(Value::as_f64), Some(100.0));
    assert_eq!(tax_details.get("raw_total_included_currency").and_then(Value::as_f64), Some(246.0));
    assert_eq!(tax_details.get("raw_total_included").and_then(Value::as_f64), Some(123.0));
    let tax_data = tax_details
        .get("taxes_data")
        .and_then(Value::as_slice)
        .unwrap()
        .first()
        .and_then(Value::as_object)
        .unwrap();
    assert_eq!(tax_data.get("raw_tax_amount_currency").and_then(Value::as_f64), Some(46.0));
    assert_eq!(tax_data.get("raw_tax_amount").and_then(Value::as_f64), Some(23.0));
    assert_eq!(tax_data.get("raw_base_amount_currency").and_then(Value::as_f64), Some(200.0));
    assert_eq!(tax_data.get("raw_base_amount").and_then(Value::as_f64), Some(100.0));

    // round_per_line rounds the divided amounts with the company currency
    let ret = recs
        .call(
            "_add_tax_details_in_base_line",
            &[Value::Object(base_line.clone()), Value::Int(1)],
            &vals! {"rounding_method": "round_per_line"},
        )
        .await
        .unwrap();
    let line = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let tax_details = line.get("tax_details").and_then(Value::as_object).unwrap();
    assert_eq!(tax_details.get("raw_total_excluded").and_then(Value::as_f64), Some(100.0));
}

#[tokio::test]
async fn test_add_tax_details_in_base_line_non_deductible_filters_reverse_charge() {
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class.clone(), ());
    let company = recs.model("res.company").browse(vec![Id::Db(1)]);
    company.set("currency_id", Value::Int(1)).await.unwrap();
    company.set("tax_calculation_rounding_method", v!("round_globally")).await.unwrap();
    let company_currency = company.recs("currency_id").await.unwrap();
    company_currency.set("rounding", v!(0.01)).await.unwrap();
    company_currency.set("decimal_places", v!(2)).await.unwrap();

    // The stand-in `_get_tax_details` has no reverse-charge data; inject one
    // by asking the base line with special_type 'non_deductible' — the
    // port must keep the non-reverse-charge data (here: none) and subtract
    // the reverse-charge amounts from total_included (nothing).
    let base_line = vals! {
        "price_unit": Value::from(100.0),
        "discount": Value::from(0.0),
        "quantity": Value::from(1.0),
        "tax_ids": v!([1]),
        "currency_id": Value::Int(1),
        "rate": Value::from(1.0),
        "special_mode": Value::Bool(false),
        "special_type": "non_deductible",
        "document_tax_mode": Value::Bool(false),
        "filter_tax_function": Value::Null,
    };
    let ret = recs
        .call(
            "_add_tax_details_in_base_line",
            &[Value::Object(base_line), Value::Int(1)],
            &Object::new(),
        )
        .await
        .unwrap();
    let line = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let tax_details = line.get("tax_details").and_then(Value::as_object).unwrap();
    assert_eq!(tax_details.get("raw_total_excluded").and_then(Value::as_f64), Some(100.0));
    let taxes_data = tax_details.get("taxes_data").and_then(Value::as_slice).unwrap();
    assert_eq!(taxes_data.len(), 1);
}

// ---------------------------------------------------------------------------
// `_round_base_lines_tax_details` (the docstring scenario)
// ---------------------------------------------------------------------------

/// The base lines of the docstring example of
/// `_round_tax_details_tax_amounts`: two lines of quantity=12.12,
/// price_unit=12.12 with a 23% price-excluded tax. The raw tax details are
/// the ones `_add_tax_details_in_base_line` produces with
/// `rounding_method='round_globally'` and rate 1.
fn docstring_base_lines() -> Vec<Value> {
    let make_line = |tax_id: i64| {
        let tax_data = vals! {
            "tax": Value::Int(tax_id),
            "taxes": Value::Array(Vec::new()),
            "group": Value::Bool(false),
            "batch": Value::Array(vec![Value::Int(tax_id)]),
            // raw values: 12.12 * 12.12 = 146.8944; tax 23% = 33.785712
            "tax_amount": Value::from(33.785712_f64),
            "tax_amount_currency": Value::from(33.785712_f64),
            "base_amount": Value::from(146.8944_f64),
            "base_amount_currency": Value::from(146.8944_f64),
            "price_include": Value::Bool(false),
            "original_price_include": Value::Bool(false),
            "is_reverse_charge": Value::Bool(false),
            "raw_tax_amount": Value::from(33.785712_f64),
            "raw_tax_amount_currency": Value::from(33.785712_f64),
            "raw_base_amount": Value::from(146.8944_f64),
            "raw_base_amount_currency": Value::from(146.8944_f64),
        };
        let total_excluded = 146.8944_f64;
        let total_included = 146.8944_f64 + 33.785712_f64;
        Value::Object(vals! {
            "record": Value::Bool(false),
            "currency_id": Value::Int(1),
            "rate": Value::from(1.0),
            "is_refund": Value::Bool(false),
            "computation_key": Value::Bool(false),
            "special_type": Value::Bool(false),
            "manual_total_excluded_currency": Value::Null,
            "manual_total_excluded": Value::Null,
            "manual_tax_amounts": Value::Bool(false),
            "tax_details": Value::Object(vals! {
                "raw_total_excluded_currency": Value::from(total_excluded),
                "raw_total_excluded": Value::from(total_excluded),
                "raw_total_included_currency": Value::from(total_included),
                "raw_total_included": Value::from(total_included),
                "taxes_data": Value::Array(vec![Value::Object(tax_data)]),
            }),
        })
    };
    vec![make_line(1), make_line(1)]
}

#[tokio::test]
async fn test_round_base_lines_tax_details_dispatches_the_document_delta() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let company = recs.model("res.company").browse(vec![Id::Db(1)]);
    company.set("currency_id", Value::Int(1)).await.unwrap();
    let company_currency = company.recs("currency_id").await.unwrap();
    company_currency.set("rounding", v!(0.01)).await.unwrap();
    company_currency.set("decimal_places", v!(2)).await.unwrap();
    let currency = recs.model("res.currency").browse(vec![Id::Db(1)]);
    currency.set("rounding", v!(0.01)).await.unwrap();
    currency.set("decimal_places", v!(2)).await.unwrap();

    // The docstring: the tax of each line is round(12.12 * 12.12 * 0.23) =
    // 33.79; the expected tax amount of the whole document is
    // round(12.12 * 12.12 * 0.23 * 2) = 67.57; the delta -0.01 goes to the
    // first line. Same for the base: 293.79 - 146.89 - 146.89 = 0.01.
    let base_lines = docstring_base_lines();
    let ret = recs
        .call(
            "_round_base_lines_tax_details",
            &[Value::from_vec(base_lines.clone()), Value::Int(1)],
            &Object::new(),
        )
        .await
        .unwrap();
    let rounded = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let lines = rounded.as_slice().unwrap();
    assert_eq!(lines.len(), 2);
    let first = lines[0].as_object().unwrap();
    let second = lines[1].as_object().unwrap();

    // Raw rounding: the raw totals are copied to the rounded fields (the
    // expected floats are Python's own `146.89 + 33.79` arithmetic)
    let details = first.get("tax_details").and_then(Value::as_object).unwrap();
    assert_eq!(details.get("total_excluded_currency").and_then(Value::as_f64), Some(146.89));
    assert_eq!(
        details.get("total_included_currency").and_then(Value::as_f64),
        Some(146.89_f64 + 33.79_f64)
    );
    // the base delta of the document: +0.01 on the first line
    assert_eq!(details.get("delta_total_excluded_currency").and_then(Value::as_f64), Some(0.01));
    assert_eq!(details.get("delta_total_excluded").and_then(Value::as_f64), Some(0.01));
    assert_eq!(
        details.get("total_included").and_then(Value::as_f64),
        Some(146.89_f64 + 33.79_f64)
    );
    let second_details = second.get("tax_details").and_then(Value::as_object).unwrap();
    assert_eq!(second_details.get("delta_total_excluded_currency").and_then(Value::as_f64), Some(0.0));

    // the tax delta: -0.01 on the first line's tax amounts (33.79 → 33.78)
    let first_tax_data = details
        .get("taxes_data")
        .and_then(Value::as_slice)
        .unwrap()
        .first()
        .and_then(Value::as_object)
        .unwrap();
    assert_eq!(first_tax_data.get("tax_amount_currency").and_then(Value::as_f64), Some(33.78));
    assert_eq!(first_tax_data.get("tax_amount").and_then(Value::as_f64), Some(33.78));
    // the base delta: +0.01 on the first line's base amounts (146.89 → 146.90;
    // the expected float is Python's own `146.89 + 0.01` arithmetic)
    assert_eq!(
        first_tax_data.get("base_amount_currency").and_then(Value::as_f64),
        Some(146.89_f64 + 0.01_f64)
    );
    assert_eq!(
        first_tax_data.get("base_amount").and_then(Value::as_f64),
        Some(146.89_f64 + 0.01_f64)
    );
    let second_tax_data = second_details
        .get("taxes_data")
        .and_then(Value::as_slice)
        .unwrap()
        .first()
        .and_then(Value::as_object)
        .unwrap();
    assert_eq!(second_tax_data.get("tax_amount_currency").and_then(Value::as_f64), Some(33.79));
    assert_eq!(second_tax_data.get("base_amount_currency").and_then(Value::as_f64), Some(146.89));

    // the port returns the updated lines; the input is untouched
    let input_details = base_lines[0].as_object().unwrap().get("tax_details").unwrap().as_object().unwrap();
    assert_eq!(input_details.get("total_excluded_currency").and_then(Value::as_f64), None);
    let _ = base_lines;
}

#[tokio::test]
async fn test_round_base_lines_tax_details_manual_tax_amounts() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let company = recs.model("res.company").browse(vec![Id::Db(1)]);
    company.set("currency_id", Value::Int(1)).await.unwrap();
    let company_currency = company.recs("currency_id").await.unwrap();
    company_currency.set("rounding", v!(0.01)).await.unwrap();
    company_currency.set("decimal_places", v!(2)).await.unwrap();
    let currency = recs.model("res.currency").browse(vec![Id::Db(1)]);
    currency.set("rounding", v!(0.01)).await.unwrap();
    currency.set("decimal_places", v!(2)).await.unwrap();

    // manual_tax_amounts override the rounded amounts; the manual local
    // amount is derived from the currency one (`total / rate`)
    let mut base_lines = docstring_base_lines();
    {
        let line = base_lines[0].as_object_mut().unwrap();
        line.insert(
            "manual_tax_amounts".to_string(),
            Value::Object(vals! {
                "1": Value::Object(vals! {
                    "tax_amount_currency": Value::from(30.0),
                    "base_amount_currency": Value::from(150.0),
                }),
            }),
        );
    }
    let ret = recs
        .call(
            "_round_base_lines_tax_details",
            &[Value::from_vec(base_lines), Value::Int(1)],
            &Object::new(),
        )
        .await
        .unwrap();
    let rounded = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let lines = rounded.as_slice().unwrap();
    let first = lines[0].as_object().unwrap();
    let details = first.get("tax_details").and_then(Value::as_object).unwrap();
    // the manual total excluded replaces the rounded one (rate 1: same)
    assert_eq!(details.get("total_excluded_currency").and_then(Value::as_f64), Some(146.89));
    let first_tax_data = details
        .get("taxes_data")
        .and_then(Value::as_slice)
        .unwrap()
        .first()
        .and_then(Value::as_object)
        .unwrap();
    assert_eq!(first_tax_data.get("tax_amount_currency").and_then(Value::as_f64), Some(30.0));
    assert_eq!(first_tax_data.get("tax_amount").and_then(Value::as_f64), Some(30.0));
    assert_eq!(first_tax_data.get("base_amount_currency").and_then(Value::as_f64), Some(150.0));
    assert_eq!(first_tax_data.get("base_amount").and_then(Value::as_f64), Some(150.0));
}

// ---------------------------------------------------------------------------
// `_get_tax_totals_summary`
// ---------------------------------------------------------------------------

/// A simple base line for the summary tests: one percent tax of its group,
/// rate 2 (the currency amounts are twice the local ones).
fn summary_base_line(tax_id: i64, tax_amount_currency: f64, base_amount_currency: f64) -> Value {
    let tax_amount = tax_amount_currency / 2.0;
    let base_amount = base_amount_currency / 2.0;
    let tax_data = vals! {
        "tax": Value::Int(tax_id),
        "taxes": Value::Array(Vec::new()),
        "tax_amount_currency": Value::from(tax_amount_currency),
        "tax_amount": Value::from(tax_amount),
        "base_amount_currency": Value::from(base_amount_currency),
        "base_amount": Value::from(base_amount),
        "raw_tax_amount_currency": Value::from(tax_amount_currency),
        "raw_tax_amount": Value::from(tax_amount),
        "raw_base_amount_currency": Value::from(base_amount_currency),
        "raw_base_amount": Value::from(base_amount),
        "price_include": Value::Bool(false),
        "is_reverse_charge": Value::Bool(false),
    };
    Value::Object(vals! {
        "record": Value::Bool(false),
        "currency_id": Value::Int(1),
        "rate": Value::from(2.0),
        "is_refund": Value::Bool(false),
        "computation_key": Value::Bool(false),
        "special_type": Value::Bool(false),
        "manual_total_excluded_currency": Value::Null,
        "manual_total_excluded": Value::Null,
        "manual_tax_amounts": Value::Bool(false),
        "tax_ids": v!([tax_id]),
        "tax_details": Value::Object(vals! {
            "raw_total_excluded_currency": Value::from(base_amount_currency),
            "raw_total_excluded": Value::from(base_amount),
            "raw_total_included_currency": Value::from(base_amount_currency + tax_amount_currency),
            "raw_total_included": Value::from(base_amount + tax_amount),
            "total_excluded_currency": Value::from(base_amount_currency),
            "total_excluded": Value::from(base_amount),
            "delta_total_excluded_currency": Value::from(0.0),
            "delta_total_excluded": Value::from(0.0),
            "taxes_data": Value::Array(vec![Value::Object(tax_data)]),
        }),
    })
}

#[tokio::test]
async fn test_get_tax_totals_summary_single_group() {
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class.clone(), ());
    let company = recs.model("res.company").browse(vec![Id::Db(1)]);
    company.set("currency_id", Value::Int(1)).await.unwrap();
    let company_currency = company.recs("currency_id").await.unwrap();
    company_currency.set("rounding", v!(0.01)).await.unwrap();
    company_currency.set("decimal_places", v!(2)).await.unwrap();
    let currency = recs.model("res.currency").browse(vec![Id::Db(1)]);
    currency.set("rounding", v!(0.01)).await.unwrap();
    currency.set("decimal_places", v!(2)).await.unwrap();
    let group = recs.model("account.tax.group").browse(vec![Id::Db(1)]);
    group.set("name", v!("GT")).await.unwrap();
    group.set("sequence", v!(1)).await.unwrap();
    group.set("preceding_subtotal", Value::Bool(false)).await.unwrap();
    group.set("pos_receipt_label", v!("A")).await.unwrap();
    let tax = recs.model("account.tax").browse(vec![Id::Db(1)]);
    tax.set("amount_type", v!("percent")).await.unwrap();
    tax.set("tax_group_id", Value::Int(1)).await.unwrap();

    // one line: base 100 (currency) / 50 (local), tax 21 / 10.5
    let base_lines = vec![summary_base_line(1, 21.0, 100.0)];
    let ret = recs
        .call(
            "_get_tax_totals_summary",
            &[],
            &vals! {
                "base_lines": Value::from_vec(base_lines),
                "currency": Value::Int(1),
                "company": Value::Int(1),
            },
        )
        .await
        .unwrap();
    let summary = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let summary = summary.as_object().unwrap();
    assert_eq!(summary.get("currency_id"), Some(&Value::Int(1)));
    assert_eq!(summary.get("has_tax_groups"), Some(&Value::Bool(true)));
    assert_eq!(summary.get("base_amount_currency").and_then(Value::as_f64), Some(100.0));
    assert_eq!(summary.get("base_amount").and_then(Value::as_f64), Some(50.0));
    assert_eq!(summary.get("tax_amount_currency").and_then(Value::as_f64), Some(21.0));
    assert_eq!(summary.get("tax_amount").and_then(Value::as_f64), Some(10.5));
    assert_eq!(summary.get("same_tax_base"), Some(&Value::Bool(true)));
    assert_eq!(summary.get("total_amount_currency").and_then(Value::as_f64), Some(121.0));
    assert_eq!(summary.get("total_amount").and_then(Value::as_f64), Some(60.5));
    let subtotals = summary.get("subtotals").and_then(Value::as_slice).unwrap();
    assert_eq!(subtotals.len(), 1);
    let subtotal = subtotals[0].as_object().unwrap();
    assert_eq!(subtotal.get("name"), Some(&v!("Untaxed Amount")));
    assert_eq!(subtotal.get("base_amount_currency").and_then(Value::as_f64), Some(100.0));
    assert_eq!(subtotal.get("tax_amount_currency").and_then(Value::as_f64), Some(21.0));
    let groups = subtotal.get("tax_groups").and_then(Value::as_slice).unwrap();
    assert_eq!(groups.len(), 1);
    let group = groups[0].as_object().unwrap();
    assert_eq!(group.get("id"), Some(&Value::Int(1)));
    assert_eq!(group.get("group_name"), Some(&v!("GT")));
    assert_eq!(group.get("group_label"), Some(&v!("A")));
    assert_eq!(group.get("involved_tax_ids"), Some(&v!([1])));
    // a percent tax: the displayed base is the flat one
    assert_eq!(group.get("display_base_amount_currency").and_then(Value::as_f64), Some(100.0));
    assert_eq!(group.get("display_base_amount").and_then(Value::as_f64), Some(50.0));
}

#[tokio::test]
async fn test_get_tax_totals_summary_empty_base_lines() {
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class.clone(), ());
    let company = recs.model("res.company").browse(vec![Id::Db(1)]);
    company.set("currency_id", Value::Int(1)).await.unwrap();
    let company_currency = company.recs("currency_id").await.unwrap();
    company_currency.set("rounding", v!(0.01)).await.unwrap();
    company_currency.set("decimal_places", v!(2)).await.unwrap();
    let currency = recs.model("res.currency").browse(vec![Id::Db(1)]);
    currency.set("rounding", v!(0.01)).await.unwrap();
    currency.set("decimal_places", v!(2)).await.unwrap();

    // no base line: the default "Untaxed Amount" subtotal only
    let ret = recs
        .call(
            "_get_tax_totals_summary",
            &[],
            &vals! {
                "base_lines": v!([]),
                "currency": Value::Int(1),
                "company": Value::Int(1),
            },
        )
        .await
        .unwrap();
    let summary = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    assert_eq!(summary.get("has_tax_groups"), Some(&Value::Bool(false)));
    assert_eq!(summary.get("base_amount_currency").and_then(Value::as_f64), Some(0.0));
    assert_eq!(summary.get("same_tax_base"), Some(&Value::Bool(true)));
    let subtotals = summary.get("subtotals").and_then(Value::as_slice).unwrap();
    assert_eq!(subtotals.len(), 1);
    assert_eq!(subtotals[0].get("name"), Some(&v!("Untaxed Amount")));
    assert_eq!(
        subtotals[0].get("tax_groups").and_then(Value::as_slice).map(|groups| groups.len()),
        Some(0)
    );
}

#[tokio::test]
async fn test_get_tax_totals_summary_cash_rounding_biggest_tax() {
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class.clone(), ());
    let company = recs.model("res.company").browse(vec![Id::Db(1)]);
    company.set("currency_id", Value::Int(1)).await.unwrap();
    let company_currency = company.recs("currency_id").await.unwrap();
    company_currency.set("rounding", v!(0.01)).await.unwrap();
    company_currency.set("decimal_places", v!(2)).await.unwrap();
    let currency = recs.model("res.currency").browse(vec![Id::Db(1)]);
    currency.set("rounding", v!(0.01)).await.unwrap();
    currency.set("decimal_places", v!(2)).await.unwrap();
    let group_one = recs.model("account.tax.group").browse(vec![Id::Db(1)]);
    group_one.set("name", v!("GT1")).await.unwrap();
    group_one.set("sequence", v!(1)).await.unwrap();
    group_one.set("preceding_subtotal", Value::Bool(false)).await.unwrap();
    group_one.set("pos_receipt_label", Value::Bool(false)).await.unwrap();
    let group_two = recs.model("account.tax.group").browse(vec![Id::Db(2)]);
    group_two.set("name", v!("GT2")).await.unwrap();
    group_two.set("sequence", v!(2)).await.unwrap();
    group_two.set("preceding_subtotal", Value::Bool(false)).await.unwrap();
    group_two.set("pos_receipt_label", Value::Bool(false)).await.unwrap();
    for (tax_id, group_id) in [(1, 1), (2, 2)] {
        let tax = recs.model("account.tax").browse(vec![Id::Db(tax_id)]);
        tax.set("amount_type", v!("percent")).await.unwrap();
        tax.set("tax_group_id", Value::Int(group_id)).await.unwrap();
    }
    let cash_rounding = recs.model("account.cash.rounding").browse(vec![Id::Db(1)]);
    cash_rounding.set("strategy", v!("biggest_tax")).await.unwrap();
    cash_rounding.set("rounding", v!(0.05)).await.unwrap();
    cash_rounding.set("rounding_method", v!("HALF-UP")).await.unwrap();

    // base 100, taxes 5.03 + 2.0 → total 107.03, expected 107.05 at 0.05 →
    // the delta 0.02 goes to the tax group with the biggest tax amount
    let base_lines = vec![summary_base_line(1, 5.03, 100.0), summary_base_line(2, 2.0, 0.0)];
    let ret = recs
        .call(
            "_get_tax_totals_summary",
            &[],
            &vals! {
                "base_lines": Value::from_vec(base_lines),
                "currency": Value::Int(1),
                "company": Value::Int(1),
                "cash_rounding": Value::Int(1),
            },
        )
        .await
        .unwrap();
    let summary = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let summary = summary.as_object().unwrap();
    assert_eq!(summary.get("has_biggest_tax_cash_rounding"), Some(&Value::Bool(true)));
    // the cash rounding of 0.02 is added to the biggest tax group (the
    // expected floats carry Python's own `5.03 + 0.02` float noise)
    let amounts = |key: &str| summary.get(key).and_then(Value::as_f64);
    assert!((amounts("tax_amount_currency").unwrap() - 7.05).abs() < 1e-9, "{summary:?}");
    assert!((amounts("total_amount_currency").unwrap() - 107.05).abs() < 1e-9, "{summary:?}");
    // no cash_rounding_base_amount key on the biggest-tax path
    assert!(summary.get("cash_rounding_base_amount_currency").is_none());
    let subtotals = summary.get("subtotals").and_then(Value::as_slice).unwrap();
    let groups = subtotals[0].get("tax_groups").and_then(Value::as_slice).unwrap();
    assert_eq!(groups.len(), 2);
    assert!((groups[0].get("tax_amount_currency").and_then(Value::as_f64).unwrap() - 5.05).abs() < 1e-9);
    assert_eq!(groups[1].get("tax_amount_currency").and_then(Value::as_f64), Some(2.0));
    assert!((subtotals[0].get("tax_amount_currency").and_then(Value::as_f64).unwrap() - 7.05).abs() < 1e-9);
}

#[tokio::test]
async fn test_get_tax_totals_summary_cash_rounding_lines() {
    let (env, class) = fixture_env();
    let recs = Records::new(env.clone(), class.clone(), ());
    let company = recs.model("res.company").browse(vec![Id::Db(1)]);
    company.set("currency_id", Value::Int(1)).await.unwrap();
    let company_currency = company.recs("currency_id").await.unwrap();
    company_currency.set("rounding", v!(0.01)).await.unwrap();
    company_currency.set("decimal_places", v!(2)).await.unwrap();
    let currency = recs.model("res.currency").browse(vec![Id::Db(1)]);
    currency.set("rounding", v!(0.01)).await.unwrap();
    currency.set("decimal_places", v!(2)).await.unwrap();
    let group = recs.model("account.tax.group").browse(vec![Id::Db(1)]);
    group.set("name", v!("GT")).await.unwrap();
    group.set("sequence", v!(1)).await.unwrap();
    group.set("preceding_subtotal", Value::Bool(false)).await.unwrap();
    group.set("pos_receipt_label", Value::Bool(false)).await.unwrap();
    let tax = recs.model("account.tax").browse(vec![Id::Db(1)]);
    tax.set("amount_type", v!("percent")).await.unwrap();
    tax.set("tax_group_id", Value::Int(1)).await.unwrap();

    // a cash-rounding base line: its totals are reported and subtracted from
    // the untaxed amounts, then added back to the total
    let mut line = summary_base_line(1, 21.0, 100.0);
    {
        let object = line.as_object_mut().unwrap();
        object.insert("special_type".to_string(), v!("cash_rounding"));
    }
    let ret = recs
        .call(
            "_get_tax_totals_summary",
            &[],
            &vals! {
                "base_lines": Value::from_vec(vec![line]),
                "currency": Value::Int(1),
                "company": Value::Int(1),
            },
        )
        .await
        .unwrap();
    let summary = match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    };
    let summary = summary.as_object().unwrap();
    assert_eq!(summary.get("cash_rounding_base_amount_currency").and_then(Value::as_f64), Some(100.0));
    assert_eq!(summary.get("cash_rounding_base_amount").and_then(Value::as_f64), Some(50.0));
    // the cash-rounding line is subtracted from the untaxed amounts
    assert_eq!(summary.get("base_amount_currency").and_then(Value::as_f64), Some(0.0));
    assert_eq!(summary.get("total_amount_currency").and_then(Value::as_f64), Some(121.0));
}
