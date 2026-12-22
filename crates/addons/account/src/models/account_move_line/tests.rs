//! Tests of the `account.move.line` port (unit
//! account-mdl-account_move_line): the model description (meta, fields,
//! method registration), the pure helpers extracted from the computes, and
//! the search/SQL helpers called through the dynamic dispatch on a detached
//! environment (no database involved).

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldArgs, MethodSpec};
use odoo_orm::model_class::{MethodChain, ModelClass};
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::computes::debit_credit_of;
use super::computes_invoice::sequence_of;
use super::computes_residual::get_domain_information;
use super::model::AccountMoveLine;

/// An `account.move.line` model class carrying this unit's meta, fields and
/// methods, in a detached environment (no database involved).
fn move_line_recs() -> Records {
    let mut registry = Registry::init("account_mdl_test", Vec::new());
    let mut class = ModelClass::new(
        "account.move.line",
        AccountMoveLine.meta(),
    );
    for field in AccountMoveLine.fields() {
        class.fields.insert(field.name.clone(), field);
    }
    for method in AccountMoveLine.methods() {
        class.methods.insert(
            method.name.to_string(),
            Arc::new(MethodChain::from_methods(vec![method])),
        );
    }
    registry.set_model("account.move.line", Arc::new(class));
    let env = Environment::detached(Arc::new(registry));
    env.model("account.move.line")
}

async fn call_value_of(recs: &Records, method: &str, args: &[Value]) -> Value {
    match recs.call(method, args, &Object::new()).await.unwrap() {
        Ret::Value(value) => value,
        other => panic!("expected a value from {method}, got {other:?}"),
    }
}

/// The `compute_sql` hooks of `residual_at_date` / `residual_currency_at_date`
/// (account_move_line.py:331, 338) resolve through the ORM: without
/// `recon_limit` they are the residual columns; with it the partial summary
/// is joined laterally on the query and added to the balance.
#[tokio::test]
async fn test_compute_sql_residual_at_date() {
    let recs = move_line_recs();
    let query = odoo_orm::query::Query::new(Some(&recs), None, None).unwrap();
    let table = query.table();
    let alias = table.alias();
    let (sql, params) = table.get_field_sql("residual_at_date").await.unwrap().sql_tuple();
    assert_eq!(sql, format!("\"{alias}\".\"amount_residual\""));
    assert!(params.is_empty());
    let (sql, _) = table.get_field_sql("residual_currency_at_date").await.unwrap().sql_tuple();
    assert_eq!(sql, format!("\"{alias}\".\"amount_residual_currency\""));

    let recs = recs.with_context(vals! {"recon_limit": "2026-12-31"});
    let query = odoo_orm::query::Query::new(Some(&recs), None, None).unwrap();
    let table = query.table();
    let (sql, _) = table.get_field_sql("residual_at_date").await.unwrap().sql_tuple();
    let summary = odoo_orm::query::_generate_table_alias(alias, "partial_summary");
    assert_eq!(sql, format!("(\"{alias}\".\"balance\" + COALESCE(\"{summary}\".\"amount_to_date\", 0.0))"));
    let (sql, _) = table.get_field_sql("residual_currency_at_date").await.unwrap().sql_tuple();
    assert_eq!(sql, format!("\"{alias}\".\"amount_currency\" + COALESCE(\"{summary}\".\"amount_currency_to_date\", 0.0)"));
    let (from, from_params) = query.from_clause().unwrap().sql_tuple();
    assert!(from.contains("LEFT JOIN LATERAL") && from.contains("account_partial_reconcile"), "{from}");
    // `recon_limit` travels as a parameter of both halves of the summary
    assert_eq!(from_params.iter().filter(|param| **param == v!("2026-12-31")).count(), 2, "{from_params:?}");
}

// ---------------------------------------------------------------------------
// The model description.
// ---------------------------------------------------------------------------

#[test]
fn test_meta_carries_the_python_class_attributes() {
    let defs = super::defs();
    assert_eq!(defs.len(), 1);
    let meta = defs[0].meta();
    assert_eq!(meta.name.as_deref(), Some("account.move.line"));
    // `_inherit = ['analytic.mixin', 'mail.track.mixin',
    //              'res.currency.rate.consolidation.mixin', 'product.catalog.line.mixin']`
    assert_eq!(
        meta.inherit,
        vec![
            "analytic.mixin".to_string(),
            "mail.track.mixin".to_string(),
            "res.currency.rate.consolidation.mixin".to_string(),
            "product.catalog.line.mixin".to_string(),
        ]
    );
    assert_eq!(meta.description.as_deref(), Some("Journal Item"));
    // `_order = "date desc, move_name desc, id"`
    assert_eq!(meta.order.as_deref(), Some("date desc, move_name desc, id"));
    // `_check_company_auto = True`
    assert!(meta.check_company_auto.unwrap_or(false));
    // The four `models.Constraint` of account_move_line.py:549-564, in order.
    let names: Vec<&str> = meta.sql_constraints.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "_check_credit_debit",
            "_check_amount_currency_balance_sign",
            "_check_accountable_required_fields",
            "_check_non_accountable_fields_null",
        ]
    );
    let credit_debit = &meta.sql_constraints[0];
    assert_eq!(
        credit_debit.definition,
        "CHECK(display_type IN ('line_section', 'line_subsection', 'line_note') OR credit * debit=0)"
    );
    assert_eq!(credit_debit.message, "Wrong credit or debit value in accounting entry!");
}

#[test]
fn test_fields_in_the_python_order() {
    let fields = AccountMoveLine.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            // === Parent fields ===
            "move_id", "journal_id", "journal_group_id", "company_id", "company_currency_id",
            "move_name", "parent_state", "date", "invoice_date", "ref", "is_storno", "sequence",
            "move_type", "fiscal_position_id",
            // === Accountable fields ===
            "account_id", "account_name", "account_code", "search_account_id", "name", "label",
            "debit", "credit", "balance", "consolidation_debit", "consolidation_credit",
            "consolidation_balance", "cumulated_balance", "currency_rate", "amount_currency",
            "currency_id", "is_same_currency", "partner_id", "is_imported",
            // === Origin fields ===
            "reconcile_model_id", "payment_id", "statement_line_id", "statement_id",
            "commercial_partner_country",
            // === Tax fields ===
            "tax_ids", "group_tax_id", "tax_line_id", "tax_group_id", "tax_base_amount",
            "tax_repartition_line_id", "tax_tag_ids", "extra_tax_data", "document_tax_mode",
            // === Reconciliation fields ===
            "amount_residual", "amount_residual_currency", "reconciled", "full_reconcile_id",
            "matched_debit_ids", "matched_credit_ids", "reconciled_lines_ids",
            "reconciled_lines_excluding_exchange_diff_ids", "open_on", "residual_at_date",
            "residual_currency_at_date", "first_reconciled_lines_id", "count_reconciled_lines",
            "first_reconciled_lines_excluding_exchange_diff_id",
            "count_reconciled_lines_excluding_exchange_diff", "exchange_move_ids",
            "matching_number", "is_account_reconcile",
            // === Related fields ===
            "account_type", "account_internal_group", "account_root_id", "product_category_id",
            // === Invoice ===
            "display_type", "collapse_composition", "collapse_prices", "parent_id", "product_id",
            "allowed_uom_ids", "product_uom_id", "quantity", "cogs_origin_id", "date_maturity",
            // === Price fields ===
            "price_unit", "price_subtotal", "price_total", "discount",
            "tax_calculation_rounding_method", "deductible_percentage",
            // === Invoice sync fields ===
            "term_key", "epd_key", "epd_needed", "epd_dirty", "discount_allocation_key",
            "discount_allocation_needed", "discount_allocation_dirty",
            // === Analytic fields ===
            "analytic_line_ids", "analytic_distribution", "has_invalid_analytics",
            // === Early Pay fields ===
            "discount_date", "discount_amount_currency", "discount_balance",
            // === Payment Fields ===
            "payment_date",
            // === Misc Information ===
            "is_refund", "no_followup",
        ]
    );
    // spot checks on the parameters of a few fields
    let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    let move_id = field_of("move_id");
    assert_eq!(move_id.string.as_deref(), Some("Journal Entry"));
    assert_eq!(move_id.required, Some(true));
    assert_eq!(move_id.readonly, Some(true));
    let journal_id = field_of("journal_id");
    assert_eq!(journal_id.related.as_deref(), Some("move_id.journal_id"));
    assert_eq!(journal_id.store, Some(true));
    assert_eq!(journal_id.precompute, Some(true));
    assert_eq!(journal_id.copy, Some(false));
    let journal_group_id = field_of("journal_group_id");
    assert_eq!(journal_group_id.string.as_deref(), Some("Ledger"));
    assert_eq!(journal_group_id.store, Some(false));
    let account_id = field_of("account_id");
    assert_eq!(
        account_id.inverse.as_ref().and_then(MethodSpec::as_name),
        Some("_inverse_account_id")
    );
    let sequence = field_of("sequence");
    assert_eq!(
        sequence.compute.as_ref().and_then(MethodSpec::as_name),
        Some("_compute_sequence")
    );
    let debit = field_of("debit");
    assert_eq!(
        debit.compute.as_ref().and_then(MethodSpec::as_name),
        Some("_compute_debit_credit")
    );
    assert_eq!(
        debit.inverse.as_ref().and_then(MethodSpec::as_name),
        Some("_inverse_debit")
    );
    // the `display_type` selection, in the order of the Python list
    let display_type = field_of("display_type");
    let FieldArgs::Selection { selection: Some(pairs), .. } = &display_type.args else {
        panic!("display_type must carry a static selection");
    };
    let pairs = match pairs {
        odoo_orm::fields::SelectionSpec::Static(pairs) => pairs,
        _ => panic!("static selection expected"),
    };
    let values: Vec<&str> = pairs.iter().map(|(value, _)| value.as_str()).collect();
    assert_eq!(
        values,
        vec![
            "product", "cogs", "tax", "discount", "rounding", "payment_term", "line_section",
            "line_subsection", "line_note", "epd", "non_deductible_product_total",
            "non_deductible_product", "non_deductible_tax",
        ]
    );
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = AccountMoveLine.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "get_views", "_get_view", "formatted_read_group",
            "_compute_display_type", "_compute_partner_id", "_compute_currency_id",
            "_compute_name", "_compute_label", "_inverse_label", "_compute_account_id",
            "_search_account_id", "_compute_is_storno", "_compute_balance",
            "_compute_debit_credit", "_compute_currency_rate", "_compute_same_currency",
            "_compute_amount_currency", "_compute_consolidation_rate",
            "_compute_cumulated_balance", "_search_open_on_date", "_compute_residual_at_date",
            "_compute_amount_residual", "_compute_allowed_uom_ids", "_compute_product_uom_id",
            "_compute_quantity", "_compute_sequence", "_compute_totals", "_compute_price_unit",
            "_compute_tax_ids", "_get_computed_taxes", "_get_default_taxes_on_vat_disabled",
            "_compute_discount_allocation_key", "_compute_discount_allocation_needed",
            "_compute_epd_key", "_compute_sql_consolidation_rate",
            "_compute_sql_debit_converted", "_compute_sql_credit_converted",
            "_compute_sql_balance_converted", "_compute_sql_residual_at_date",
            "_compute_sql_residual_currency_at_date",
        ]
    );
    let flags_of = |name: &str| {
        methods
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.flags.clone())
            .unwrap()
    };
    // @api.model
    for name in ["get_views", "_get_view", "formatted_read_group", "_search_account_id"] {
        assert!(flags_of(name).model, "{name} must be @api.model");
    }
    // @api.depends
    assert_eq!(flags_of("_compute_display_type").depends, vec!["move_id"]);
    assert_eq!(
        flags_of("_compute_name").depends,
        vec!["product_id", "move_id.ref", "move_id.payment_reference"]
    );
    assert_eq!(
        flags_of("_compute_amount_residual").depends,
        vec![
            "debit",
            "credit",
            "amount_currency",
            "account_id",
            "currency_id",
            "company_id",
            "matched_debit_ids",
            "matched_credit_ids",
        ]
    );
    // @api.depends_context
    assert_eq!(flags_of("_compute_label").depends_context, vec!["display_default_code"]);
    assert_eq!(
        flags_of("_compute_consolidation_rate").depends_context,
        vec!["allowed_company_ids", "currency_translation", "date_from", "date_to", "cta_date_to"]
    );
    assert_eq!(
        flags_of("_compute_cumulated_balance").depends_context,
        vec!["order_cumulated_balance", "domain_cumulated_balance"]
    );
    assert_eq!(flags_of("_compute_residual_at_date").depends_context, vec!["recon_limit"]);
}

// ---------------------------------------------------------------------------
// The pure helpers.
// ---------------------------------------------------------------------------

#[test]
fn test_sequence_of_matches_the_seq_map() {
    // `seq_map` of _compute_sequence (account_move_line.py:1247-1251)
    assert_eq!(sequence_of("tax"), 10000);
    assert_eq!(sequence_of("rounding"), 11000);
    assert_eq!(sequence_of("payment_term"), 12000);
    assert_eq!(sequence_of("product"), 100);
    assert_eq!(sequence_of("line_section"), 100);
    assert_eq!(sequence_of(""), 100);
}

#[test]
fn test_debit_credit_of_matches_the_python_sign_logic() {
    // _compute_debit_credit (account_move_line.py:862-867)
    assert_eq!(debit_credit_of(100.0, false), (100.0, 0.0));
    assert_eq!(debit_credit_of(-100.0, false), (0.0, 100.0));
    assert_eq!(debit_credit_of(0.0, false), (0.0, 0.0));
    // storno mode: a positive balance gives a negative credit, a negative one a
    // negative debit (the roles are swapped without flipping the sign)
    assert_eq!(debit_credit_of(100.0, true), (0.0, -100.0));
    assert_eq!(debit_credit_of(-100.0, true), (-100.0, 0.0));
    assert_eq!(debit_credit_of(0.0, true), (0.0, 0.0));
}

#[test]
fn test_get_domain_information_scans_the_domain() {
    let display_types = [
        "product", "cogs", "tax", "discount", "rounding", "payment_term", "line_section",
        "line_subsection", "line_note", "epd", "non_deductible_product_total",
        "non_deductible_product", "non_deductible_tax",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect::<Vec<_>>();
    let leaf = |field: &str, operator: &str, value: Value| {
        Value::from_vec(vec![Value::from(field), Value::from(operator), value])
    };

    // a single account_id, nothing else
    let (account_id, parent_state) =
        get_domain_information(&[leaf("account_id", "=", Value::Int(5))], &display_types);
    assert_eq!(account_id, Some(5));
    assert!(parent_state.is_empty());

    // a single account_id in a one-element list, plus an ignored date filter
    let (account_id, parent_state) = get_domain_information(
        &[
            leaf("account_id", "in", Value::from_vec(vec![Value::Int(7)])),
            leaf("date", ">=", Value::from("2024-01-01")),
            leaf("display_type", "not in", Value::from_vec(vec![v!("line_section")])),
        ],
        &display_types,
    );
    assert_eq!(account_id, Some(7));
    assert!(parent_state.is_empty());

    // parent_state filters are returned, AND operators are ignored
    let state_leaf = leaf("parent_state", "=", v!("posted"));
    let (account_id, parent_state) = get_domain_information(
        &[
            v!("&"),
            leaf("account_id", "=", Value::Int(3)),
            state_leaf.clone(),
        ],
        &display_types,
    );
    assert_eq!(account_id, Some(3));
    assert_eq!(parent_state, vec![state_leaf]);

    // `in` display_type values must all be non-section types
    let (account_id, _) = get_domain_information(
        &[
            leaf("account_id", "=", Value::Int(3)),
            leaf("display_type", "in", Value::from_vec(vec![v!("product"), v!("tax")])),
        ],
        &display_types,
    );
    assert_eq!(account_id, Some(3));
    // a section type in an `in` filter invalidates the domain
    let (account_id, parent_state) = get_domain_information(
        &[
            leaf("account_id", "=", Value::Int(3)),
            leaf("display_type", "in", Value::from_vec(vec![v!("product"), v!("line_section")])),
        ],
        &display_types,
    );
    assert_eq!(account_id, None);
    assert!(parent_state.is_empty());

    // anything else invalidates the domain
    for element in [
        leaf("partner_id", "=", Value::Int(1)),
        leaf("date", "in", Value::from_vec(vec![v!("2024-01-01")])),
        leaf("account_id", "!=", Value::Int(1)),
    ] {
        let (account_id, parent_state) = get_domain_information(&[element], &display_types);
        assert_eq!(account_id, None);
        assert!(parent_state.is_empty());
    }
}

// ---------------------------------------------------------------------------
// Search helpers through the dynamic dispatch.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_search_open_on_date_returns_nothing() {
    let recs = move_line_recs();
    let result = call_value_of(&recs, "_search_open_on_date", &[v!("="), Value::Int(1)]).await;
    assert_eq!(result.as_slice(), Some(&[][..]));
}

#[tokio::test]
async fn test_search_account_id_keeps_list_values() {
    let recs = move_line_recs();
    // a list value is returned as is, with the translated operator
    let result = call_value_of(
        &recs,
        "_search_account_id",
        &[v!("not any"), Value::from_vec(vec![Value::Int(1), Value::Int(2)])],
    )
    .await;
    let leaf = result.as_slice().unwrap();
    assert_eq!(leaf[0].as_str(), Some("account_id"));
    assert_eq!(leaf[1].as_str(), Some("not any"));
    assert_eq!(
        leaf[2].as_slice().map(|items| items.iter().map(Value::as_i64).collect::<Vec<_>>()),
        Some(vec![Some(1), Some(2)])
    );
}

// ---------------------------------------------------------------------------
// The partial-summary join helper.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_join_partial_summary_query_adds_the_lateral_join() {
    let recs = move_line_recs().with_context(vals! {"recon_limit": "2024-01-15"});
    let query = odoo_orm::query::Query::new(Some(&recs), None, None).unwrap();
    let table = query.table();
    let alias = super::sql_computes::join_partial_summary_query(&recs, &table).unwrap();
    // Python: `table._make_alias('partial_summary')`
    assert_eq!(alias.alias(), "account_move_line__partial_summary");
    let kind = query.join_kind("account_move_line__partial_summary").unwrap();
    let kind = kind.expect("the lateral join must be registered");
    assert!(kind.to_string().to_uppercase().contains("LATERAL"), "{kind}");

    // without a recon_limit in the context, the assertion fails
    let recs = move_line_recs();
    let query = odoo_orm::query::Query::new(Some(&recs), None, None).unwrap();
    let table = query.table();
    let err = super::sql_computes::join_partial_summary_query(&recs, &table).unwrap_err();
    assert!(!err.is_user_error());
}
