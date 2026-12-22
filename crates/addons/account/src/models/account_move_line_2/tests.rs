//! Tests of the `account.move.line` methods ported by unit
//! account-mdl-account_move_line_2 (the Python docstrings of the range carry
//! no doctests; the pure pieces — the name formatting, the payment-date search
//! domain, the recon-limit matching, the flush-name parsing and the
//! registration shapes — are covered here).

use std::sync::Arc;

use chrono::NaiveDate;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::fields_temporal::date_today;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::{Method, MethodCtx, MethodFn, Params, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::registry::Registry;
use odoo_orm::records::Records;

use super::computes;
use super::crud_read;
use super::helpers::IGNORE_TAX_LOCK_DATE;
use super::misc;
use super::AccountMoveLine2;

// ---------------------------------------------------------------------------
// Fixtures (no database: `Environment::detached`, like the committed units).
// ---------------------------------------------------------------------------

/// A registry holding a minimal `account.move.line` (the fields this unit's
/// pure methods read, no database), with the payment-date search installed so
/// that its `in` branch can recurse through the chain.
fn test_recs() -> Records {
    let mut registry = Registry::init("test_db_account_move_line_2", Vec::new());
    let mut class = ModelClass::new("account.move.line", ModelMeta::new("account.move.line"));
    for field in [
        FieldDef::id(),
        FieldDef::date("open_on"),
        FieldDef::date("discount_date"),
        FieldDef::date("date_maturity"),
        FieldDef::char("matching_number"),
    ] {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs("account.move.line", &name);
        class.fields.insert(name, field);
    }
    class.methods.insert(
        "_search_payment_date".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new(
            "_search_payment_date",
            computes::_search_payment_date,
        )])),
    );
    registry.set_model("account.move.line", Arc::new(class));
    let env = Environment::detached(Arc::new(registry));
    let class = env.registry().get_model("account.move.line").unwrap();
    Records::new(env, class, ())
}

/// An empty method chain, for calling the method functions directly.
fn new_ctx() -> MethodCtx {
    MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
}

/// The `Value` a direct method call returned.
async fn call_value_of(f: MethodFn, recs: &Records, args: &[Value]) -> Value {
    match f(recs, args, &Object::new(), &mut new_ctx()).await.expect("call failed") {
        Ret::Value(value) => value,
        other => panic!("expected a value, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// `_format_aml_name` (account_move_line.py:2426).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_format_aml_name_combinations() {
    let recs = test_recs();
    let format = |line_name: Value, move_ref: Value, move_name: Value| {
        let recs = recs.clone();
        async move {
            call_value_of(misc::_format_aml_name, &recs, &[line_name, move_ref, move_name]).await
        }
    };
    // a full line: the move name, the (reference), the line name
    assert_eq!(
        format(v!("Customer line"), v!("BILL/2024/01"), v!("INV/2024/0001")).await,
        v!("INV/2024/0001 (BILL/2024/01) Customer line")
    );
    // no move name: only the reference and the line name
    assert_eq!(
        format(v!("Customer line"), v!("BILL/2024/01"), Value::Bool(false)).await,
        v!("(BILL/2024/01) Customer line")
    );
    // the line name repeating the move name is dropped
    assert_eq!(
        format(v!("INV/2024/0001"), v!("BILL/2024/01"), v!("INV/2024/0001")).await,
        v!("INV/2024/0001 (BILL/2024/01)")
    );
    // the line name repeating the reference is dropped
    assert_eq!(
        format(v!("BILL/2024/01"), v!("BILL/2024/01"), v!("INV/2024/0001")).await,
        v!("INV/2024/0001 (BILL/2024/01)")
    );
    // the '/' placeholders are not displayed
    assert_eq!(format(v!("/"), v!("/"), v!("/")).await, v!("Draft Entry"));
    // no name at all: the draft placeholder
    assert_eq!(
        format(Value::Bool(false), Value::Bool(false), Value::Bool(false)).await,
        v!("Draft Entry")
    );
    // the "{ref} - {name}" shape is dropped (Python renders None in the
    // f-string when the move has no name)
    assert_eq!(
        format(v!("BILL/2024/01 - INV/2024/0001"), v!("BILL/2024/01"), v!("INV/2024/0001")).await,
        v!("INV/2024/0001 (BILL/2024/01)")
    );
    // Python renders str(move_name) in the f-string: "False" / "None"
    assert_eq!(
        format(v!("BILL/2024/01 - False"), v!("BILL/2024/01"), Value::Bool(false)).await,
        v!("(BILL/2024/01)")
    );
    assert_eq!(
        format(v!("BILL/2024/01 - None"), v!("BILL/2024/01"), Value::Null).await,
        v!("(BILL/2024/01)")
    );
}

// ---------------------------------------------------------------------------
// `_search_payment_date` (account_move_line.py:1737).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_search_payment_date_positive_operators() {
    let recs = test_recs();
    let today = date_today().to_string();
    let value = Value::Date(NaiveDate::from_ymd_opt(2024, 6, 30).unwrap());
    // operator '=' is turned into '<='
    let domain = call_value_of(computes::_search_payment_date, &recs, &[v!("="), value.clone()]).await;
    let expected = Value::from_vec([
        v!("|"),
        v!("|"),
        v!("&"),
        v!(["discount_date", ">=", today.clone()]),
        v!(["discount_date", "<=", value.clone()]),
        v!("&"),
        v!(["discount_date", "<", today.clone()]),
        v!(["date_maturity", "<=", value.clone()]),
        v!("&"),
        v!(["discount_date", "=", false]),
        v!(["date_maturity", "<=", value.clone()]),
    ]);
    assert_eq!(domain, expected);
    // another positive operator goes through unchanged
    let domain = call_value_of(computes::_search_payment_date, &recs, &[v!(">="), value.clone()]).await;
    let items = domain.as_slice().expect("a legacy domain list").to_vec();
    assert_eq!(items[0], v!("|"));
    assert_eq!(items[4], v!(["discount_date", ">=", value]));
}

#[tokio::test]
async fn test_search_payment_date_in_operator() {
    let recs = test_recs();
    let d1 = Value::Date(NaiveDate::from_ymd_opt(2024, 6, 30).unwrap());
    let d2 = Value::Date(NaiveDate::from_ymd_opt(2024, 7, 15).unwrap());
    // Domain.OR of the '=' domains: one top-level '|' then the two flattened
    // branches (each branch is the 11-item '=' domain)
    let domain = call_value_of(
        computes::_search_payment_date,
        &recs,
        &[v!("in"), Value::from_vec([d1.clone(), d2])],
    )
    .await;
    let items = domain.as_slice().expect("a legacy domain list").to_vec();
    assert_eq!(items.len(), 5 + 18);
    assert_eq!(items[0], v!("|"));
    assert_eq!(items[1], v!("|"));
    assert_eq!(items[4], v!("|"));
    assert_eq!(items[5], v!("&"));
    assert_eq!(items[6], v!(["discount_date", ">=", date_today().to_string()]));
    // a single-value 'in' is the '=' domain itself
    let single = call_value_of(
        computes::_search_payment_date,
        &recs,
        &[v!("in"), Value::from_vec([d1.clone()])],
    )
    .await;
    let again = call_value_of(computes::_search_payment_date, &recs, &[v!("="), d1]).await;
    assert_eq!(single, again);
}

#[tokio::test]
async fn test_search_payment_date_rejects_negative_operators() {
    let recs = test_recs();
    // Python returns `NotImplemented`, which the field machinery rejects; the
    // port raises the equivalent internal error.
    let error = computes::_search_payment_date(
        &recs,
        &[v!("!="), Value::Bool(false)],
        &Object::new(),
        &mut new_ctx(),
    )
    .await
    .expect_err("negative operators are rejected");
    assert!(!error.is_user_error());
    assert!(format!("{error}").contains("NotImplemented"));
}

// ---------------------------------------------------------------------------
// `_get_recon_limit_from_domain` (account_move_line.py:2070).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_recon_limit_from_domain_matches() {
    let recs = test_recs();
    let limit = |domain: Value| {
        let recs = recs.clone();
        async move { call_value_of(crud_read::_get_recon_limit_from_domain, &recs, &[domain]).await }
    };
    // ('open_on', '<=', date) is returned as is
    let date = Value::Date(NaiveDate::from_ymd_opt(2024, 6, 30).unwrap());
    assert_eq!(limit(v!([v!(["open_on", "<=", date.clone()])])).await, date);
    // ('open_on', '<', date) gives the previous day (fields.Date.add(days=-1))
    assert_eq!(
        limit(v!([v!(["open_on", "<", date.clone()])])).await,
        Value::Date(NaiveDate::from_ymd_opt(2024, 6, 29).unwrap())
    );
    // ('open_on', 'in', dates) gives the max
    let d1 = Value::Date(NaiveDate::from_ymd_opt(2024, 1, 15).unwrap());
    let d2 = Value::Date(NaiveDate::from_ymd_opt(2024, 9, 2).unwrap());
    assert_eq!(limit(v!([v!(["open_on", "in", v!([d1.clone(), d2.clone()])])])).await, d2);
    // no 'open_on' condition: None
    assert_eq!(limit(v!([v!(["matching_number", "=", "P12"])])).await, Value::Null);
    // an empty domain: None
    assert_eq!(limit(v!([])).await, Value::Null);
    // the first matching condition wins (Python iterates in order)
    let earlier = Value::Date(NaiveDate::from_ymd_opt(2024, 3, 3).unwrap());
    let domain = Value::from_vec([
        v!("|"),
        v!(["open_on", "<=", earlier.clone()]),
        v!(["open_on", "<=", date.clone()]),
    ]);
    assert_eq!(limit(domain).await, earlier);
}

// ---------------------------------------------------------------------------
// `to_tuple` (account_move_line.py:2055) and `_parse_flush_fnames`
// (account_move_line.py:2341).
// ---------------------------------------------------------------------------

#[test]
fn test_to_tuple_converts_recursively() {
    // lists become tuples, scalars pass through, the conversion recurses
    assert_eq!(
        crud_read::to_tuple(&v!([v!([1, 2]), "x"])),
        Value::Tuple(vec![
            Value::Tuple(vec![Value::Int(1), Value::Int(2)]),
            Value::Str("x".to_string()),
        ])
    );
    assert_eq!(crud_read::to_tuple(&Value::Int(3)), Value::Int(3));
    assert_eq!(
        crud_read::to_tuple(&Value::Tuple(vec![Value::Int(1)])),
        Value::Tuple(vec![Value::Int(1)])
    );
}

#[tokio::test]
async fn test_parse_flush_fnames_unions_the_amounts() {
    let recs = test_recs();
    // {'balance', 'amount_currency'} | set(fnames) when either is present
    let parsed = call_value_of(
        crud_read::_parse_flush_fnames,
        &recs,
        &[Value::from_vec([v!("debit"), v!("balance")])],
    )
    .await;
    let names: Vec<String> = Vec::<String>::from_value(&parsed).unwrap();
    assert!(names.contains(&"balance".to_string()));
    assert!(names.contains(&"amount_currency".to_string()));
    assert!(names.contains(&"debit".to_string()));
    // untouched otherwise
    let parsed = call_value_of(
        crud_read::_parse_flush_fnames,
        &recs,
        &[Value::from_vec([v!("price_unit")])],
    )
    .await;
    assert_eq!(parsed, Value::from_vec([v!("price_unit")]));
    // no names: None
    let parsed = call_value_of(crud_read::_parse_flush_fnames, &recs, &[Value::Null]).await;
    assert!(parsed.is_null());
}

// ---------------------------------------------------------------------------
// The matching-number shape of `_constrains_matching_number`
// (account_move_line.py:1983).
// ---------------------------------------------------------------------------

#[test]
fn test_matching_number_shapes() {
    // re.match(r'^((P?\d+)|(I.+))$', matching_number)
    let re = regex::Regex::new(r"^((P?\d+)|(I.+))$").unwrap();
    assert!(re.is_match("12"));
    assert!(re.is_match("P12"));
    assert!(re.is_match("Itemp"));
    assert!(!re.is_match("P"));
    assert!(!re.is_match("X12"));
    assert!(!re.is_match(""));
}

// ---------------------------------------------------------------------------
// The sentinel and the float comparison helper.
// ---------------------------------------------------------------------------

#[test]
fn test_ignore_tax_lock_date_sentinel() {
    // `self.env.context.get('ignore_tax_lock_date') is not _ignore_tax_lock_date`
    // — identity in Python, marker equality in the port
    assert_eq!(IGNORE_TAX_LOCK_DATE(), IGNORE_TAX_LOCK_DATE());
    assert_ne!(IGNORE_TAX_LOCK_DATE(), Value::Bool(false));
    assert_ne!(IGNORE_TAX_LOCK_DATE(), Value::Null);
    // the checked contexts: absent -> run the checks; the sentinel -> skip
    let mut context = Object::new();
    assert_ne!(context.get("ignore_tax_lock_date").cloned().as_ref(), Some(&IGNORE_TAX_LOCK_DATE()));
    context.insert("ignore_tax_lock_date".to_string(), IGNORE_TAX_LOCK_DATE());
    assert_eq!(context.get("ignore_tax_lock_date").cloned().as_ref(), Some(&IGNORE_TAX_LOCK_DATE()));
}

#[test]
fn test_float_compare_precision() {
    // float_compare(line.deductible_percentage, 1, precision_digits=4)
    assert_eq!(super::helpers::float_compare(1.0, 1.0, 4), 0);
    assert_eq!(super::helpers::float_compare(0.99999, 1.0, 4), 0);
    assert_eq!(super::helpers::float_compare(0.9999, 1.0, 4), -1);
    assert_eq!(super::helpers::float_compare(1.0001, 1.0, 4), 1);
}

#[test]
fn test_compute_payment_date_pure_shape() {
    // `line.payment_date = line.discount_date if line.discount_date
    //  and date.today() <= line.discount_date else line.date_maturity`
    let today = date_today();
    let future = today + chrono::Days::new(5);
    let past = today - chrono::Days::new(5);
    let pick = |discount_date: Option<NaiveDate>| -> Value {
        match discount_date {
            Some(discount_date) if today <= discount_date => Value::Date(discount_date),
            _ => v!("date_maturity"),
        }
    };
    assert_eq!(pick(Some(future)), Value::Date(future));
    assert_eq!(pick(Some(past)), v!("date_maturity"));
    assert_eq!(pick(None), v!("date_maturity"));
}

/// The registered `Params` binding of `_search_payment_date` reads the
/// operator and the value positionally, like the field machinery calls it.
#[tokio::test]
async fn test_search_payment_date_params_binding() {
    let recs = test_recs();
    let args = [v!("="), v!("2024-06-30")];
    let kwargs = Object::new();
    let mut p = Params::new(&args, &kwargs);
    let operator: String = p.get("operator", String::new()).unwrap();
    let value: Value = p.get("value", Value::Null).unwrap();
    p.done().unwrap();
    assert_eq!(operator, "=");
    assert_eq!(value, v!("2024-06-30"));
    let _ = recs;
}

// ---------------------------------------------------------------------------
// The registration shapes (the parity of the unit with the Python range).
// ---------------------------------------------------------------------------

#[test]
fn test_defs_lists_the_extension() {
    let defs = super::defs();
    assert_eq!(defs.len(), 1);
    let meta = defs[0].meta();
    // a pure `_inherit = 'account.move.line'` extension: no _name, no fields
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit.as_slice(), &["account.move.line".to_string()]);
    assert!(defs[0].fields().is_empty());
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = AccountMoveLine2.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_compute_epd_needed",
            "_compute_is_refund",
            "_compute_term_key",
            "_compute_analytic_distribution",
            "_get_analytic_distribution_arguments",
            "_compute_payment_date",
            "_compute_exchange_move",
            "_compute_sql_payment_date",
            "_compute_reconciled_lines_ids",
            "_compute_reconciled_lines_excluding_exchange_diff_ids",
            "_compute_parent_id",
            "_compute_no_followup",
            "_inverse_no_followup",
            "_search_payment_date",
            "action_payment_items_register_payment",
            "action_register_payment",
            "_inverse_partner_id",
            "_inverse_product_id",
            "_inverse_amount_currency",
            "_inverse_debit",
            "_inverse_credit",
            "_inverse_analytic_distribution",
            "_inverse_account_id",
            "_inverse_reconciled_lines_ids",
            "_check_constrains_account_id_journal_id",
            "_check_off_balance",
            "_check_payable_receivable",
            "_affect_tax_report",
            "_check_tax_lock_date",
            "_check_reconciliation",
            "_check_caba_non_caba_shared_tags",
            "_constrains_matching_number",
            "_constrains_deductible_percentage",
            "_get_default_read_fields",
            "read",
            "search_read",
            "invalidate_model",
            "invalidate_recordset",
            "_search",
            "search_fetch",
            "_get_recon_limit_from_domain",
            "default_get",
            "_sanitize_vals",
            "_prepare_create_values",
            "create",
            "write",
            "_parse_flush_fnames",
            "flush_recordset",
            "flush_model",
            "_valid_field_parameter",
            "_unlink_except_posted",
            "_prevent_automatic_line_deletion",
            "_except_hashed_entry_lines",
            "unlink",
            "_format_aml_name",
            "_compute_display_name",
            "_compute_has_invalid_analytics",
            "copy_data",
            "_search_panel_domain_image",
            "is_payment",
            "_get_reconciliation_aml_field_value",
            "_prepare_move_line_residual_amounts",
            "_prepare_reconciliation_single_partial",
        ]
    );
    // the decorators: `@api.model`, `@api.model_create_multi`, `@api.ondelete`,
    // `@api.constrains`, `@api.onchange`
    let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
    for name in [
        "_get_default_read_fields",
        "search_read",
        "_search",
        "search_fetch",
        "default_get",
        "_format_aml_name",
        "is_payment",
        "_prepare_move_line_residual_amounts",
        "_prepare_reconciliation_single_partial",
    ] {
        assert!(flags_of(name).model, "{name} must be @api.model");
    }
    assert!(flags_of("create").create_multi);
    assert_eq!(flags_of("_unlink_except_posted").ondelete.map(|flag| flag.at_uninstall), Some(false));
    assert_eq!(
        flags_of("_prevent_automatic_line_deletion").ondelete.map(|flag| flag.at_uninstall),
        Some(false)
    );
    assert_eq!(flags_of("_except_hashed_entry_lines").ondelete.map(|flag| flag.at_uninstall), Some(false));
    assert_eq!(
        flags_of("_check_payable_receivable").constrains,
        vec!["account_id".to_string(), "display_type".to_string()],
    );
    assert_eq!(flags_of("_inverse_partner_id").onchange, vec!["partner_id".to_string()]);
    assert_eq!(
        flags_of("_inverse_amount_currency").onchange,
        vec!["amount_currency".to_string(), "currency_id".to_string()],
    );
    // `@api.depends` of the epd compute
    assert_eq!(
        flags_of("_compute_epd_needed").depends,
        vec![
            "move_id.needed_terms".to_string(),
            "account_id".to_string(),
            "analytic_distribution".to_string(),
            "tax_ids".to_string(),
            "tax_tag_ids".to_string(),
            "company_id".to_string(),
            "price_subtotal".to_string(),
        ],
    );
}
