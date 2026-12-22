//! Tests of the `account_move.py` L1583-3076 port: the registration of the 86
//! methods of this range on the `account.move` extension, their decorator
//! metadata (`@api.depends`, `@api.constrains`, `@api.onchange`,
//! `@api.depends_context`), and the pure helpers. The Python file has no
//! doctest in this range; the database-dependent bodies cannot run without
//! PostgreSQL (see the status file).

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

use super::{defs, AccountMove3};

/// The registered method of ``name`` (panics when absent, like Python's
/// `AttributeError`).
fn registered(name: &str) -> Method {
    AccountMove3
        .methods()
        .into_iter()
        .find(|method| method.name == name)
        .unwrap_or_else(|| panic!("method {name:?} is not registered"))
}

#[test]
fn defs_lists_the_pure_extension() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    // a pure `_inherit = 'account.move'` extension: no `_name`
    let meta: ModelMeta = defs[0].meta();
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["account.move".to_string()]);
    // no field is declared in lines 1583-3076
    assert!(defs[0].fields().is_empty());
    let _ = Arc::new(AccountMove3); // the ModelDef is shareable (Send + Sync)
}

#[test]
fn all_methods_of_the_range_are_registered() {
    let methods = AccountMove3.methods();
    // 86 `def`s in account_move.py lines 1583-3076
    assert_eq!(methods.len(), 86);
    // the registration order follows the Python file order
    assert_eq!(methods[0].name, "_prepare_payments_widget_reconciled_info");
    assert_eq!(methods[1].name, "_compute_payments_widget_reconciled_info");
    assert_eq!(methods[2].name, "_get_product_base_line_currency_rate");
    assert_eq!(methods[10].name, "_get_rounded_base_and_tax_lines");
    assert_eq!(methods[11].name, "_compute_tax_totals");
    assert_eq!(methods[34].name, "_compute_duplicated_ref_ids");
    assert_eq!(methods[61].name, "_inverse_tax_totals");
    assert_eq!(methods[78].name, "_check_balanced");
    assert_eq!(methods[79].name, "_get_unbalanced_moves");
    assert_eq!(methods[85].name, "_check_statement_journal");
}

#[test]
fn compute_flags_match_the_python_decorators() {
    let m = registered("_compute_payments_widget_reconciled_info");
    assert_eq!(m.flags.depends, ["move_type", "line_ids.amount_residual"]);
    assert_eq!(m.flags.depends_context, ["uid"]);

    let m = registered("_compute_tax_totals");
    assert_eq!(m.flags.depends_context, ["lang"]);
    assert_eq!(
        m.flags.depends,
        [
            "invoice_line_ids.currency_rate",
            "invoice_line_ids.tax_base_amount",
            "invoice_line_ids.tax_line_id",
            "invoice_line_ids.price_total",
            "invoice_line_ids.price_subtotal",
            "invoice_payment_term_id",
            "invoice_cash_rounding_id",
            "partner_id",
            "currency_id",
            "document_tax_mode",
            "line_ids.display_type",
            "line_ids.tax_repartition_line_id",
        ]
    );

    let m = registered("_compute_payment_term_details");
    assert_eq!(m.flags.depends, ["show_payment_term_details"]);

    let m = registered("_compute_duplicated_ref_ids");
    // `@api.depends(lambda self: self._duplicated_ref_ids_depends())`, flattened
    assert_eq!(
        m.flags.depends,
        ["ref", "move_type", "partner_id", "invoice_date", "tax_totals", "currency_id"]
    );

    let m = registered("_compute_taxes_legal_notes");
    assert_eq!(m.flags.depends, ["line_ids.tax_ids"]);
    assert_eq!(m.flags.depends_context, ["lang"]);

    let m = registered("_compute_reconciled_payment_ids");
    assert_eq!(
        m.flags.depends,
        [
            "line_ids.matched_debit_ids",
            "line_ids.matched_credit_ids",
            "matched_payment_ids",
            "matched_payment_ids.state",
        ]
    );
}

#[test]
fn constrains_flags_match_the_python_decorators() {
    let m = registered("_require_bill_date_for_autopost");
    assert_eq!(m.flags.constrains, ["auto_post", "invoice_date"]);
    let m = registered("_check_journal_move_type");
    assert_eq!(m.flags.constrains, ["journal_id", "move_type"]);
    let m = registered("_validate_taxes_country");
    assert_eq!(m.flags.constrains, ["line_ids", "fiscal_position_id", "company_id"]);
    let m = registered("_check_invoice_currency_rate");
    assert_eq!(m.flags.constrains, ["invoice_currency_rate"]);
    let m = registered("_check_statement_journal");
    assert_eq!(m.flags.constrains, ["journal_id"]);
}

#[test]
fn onchange_flags_match_the_python_decorators() {
    for (name, field) in [
        ("_inverse_partner_id", "partner_id"),
        ("_inverse_company_id", "company_id"),
        ("_inverse_currency_id", "currency_id"),
        ("_inverse_journal_id", "journal_id"),
        ("_inverse_payment_reference", "payment_reference"),
        ("_inverse_invoice_payment_term_id", "invoice_payment_term_id"),
        ("_onchange_date", "date"),
        ("_onchange_invoice_vendor_bill", "invoice_vendor_bill_id"),
        ("_onchange_fpos_id_show_update_fpos", "fiscal_position_id"),
        ("_onchange_partner_id", "partner_id"),
        ("_onchange_journal_id", "journal_id"),
        ("_onchange_document_tax_mode", "document_tax_mode"),
    ] {
        let m = registered(name);
        assert_eq!(m.flags.onchange, [field], "onchange flag of {name}");
    }
    let m = registered("_onchange_name_warning");
    assert_eq!(m.flags.onchange, ["name", "highest_name"]);
    let m = registered("_onchange_ineffective_cash_rounding");
    assert_eq!(m.flags.onchange, ["invoice_cash_rounding_id", "tax_totals"]);
}

#[test]
fn plain_methods_carry_no_decorator() {
    for name in [
        "_prepare_payments_widget_reconciled_info",
        "_get_rounded_base_and_tax_lines",
        "_need_cancel_request",
        "_build_credit_warning_message",
        "_duplicated_ref_ids_depends",
        "_get_alerts",
        "_inverse_delivery_date",
        "_inverse_name",
        "_check_fiscal_lock_dates",
    ] {
        let m = registered(name);
        assert!(m.flags.depends.is_empty(), "depends of {name}");
        assert!(m.flags.depends_context.is_empty(), "depends_context of {name}");
        assert!(m.flags.constrains.is_empty(), "constrains of {name}");
        assert!(m.flags.onchange.is_empty(), "onchange of {name}");
    }
}

mod duplicates_table {
    use odoo::prelude::*;

    use super::super::duplicates::duplicate_move_types_of;

    fn tuple(types: &[&str]) -> Value {
        Value::Tuple(types.iter().map(|entry| Value::from(*entry)).collect())
    }

    #[test]
    fn test_duplicate_move_types_matches_the_python_dict() {
        // every entry of the Python dict of account_move.py:2241-2248
        assert_eq!(
            duplicate_move_types_of("out_invoice").unwrap(),
            tuple(&["out_invoice", "out_receipt"])
        );
        assert_eq!(
            duplicate_move_types_of("out_receipt").unwrap(),
            tuple(&["out_invoice", "out_receipt"])
        );
        assert_eq!(duplicate_move_types_of("out_refund").unwrap(), tuple(&["out_refund"]));
        assert_eq!(
            duplicate_move_types_of("in_invoice").unwrap(),
            tuple(&["in_invoice", "in_receipt"])
        );
        assert_eq!(
            duplicate_move_types_of("in_receipt").unwrap(),
            tuple(&["in_invoice", "in_receipt"])
        );
        assert_eq!(duplicate_move_types_of("in_refund").unwrap(), tuple(&["in_refund"]));
        // an unknown type is a KeyError-like internal error
        let err = duplicate_move_types_of("entry").unwrap_err();
        assert!(!err.is_user_error());
        assert!(format!("{err}").contains("entry"));
    }
}
