//! Tests of the `account.move` defining unit (no database needed): the meta,
//! the field and method registration tables (a constant table per the porting
//! brief) and the local transcriptions of the module constants.

use super::*;
use model::AccountMove;

use odoo::prelude::*;
use odoo_orm::fields::FieldDef;

#[test]
fn test_meta_describes_the_python_class() {
    let mv = AccountMove;
    assert_eq!(mv.module(), "account");
    let meta = mv.meta();
    assert_eq!(meta.name.as_deref(), Some("account.move"));
    assert_eq!(
        meta.inherit,
        vec![
            "portal.mixin".to_string(),
            "mail.thread.main.attachment".to_string(),
            "mail.activity.mixin".to_string(),
            "sequence.mixin".to_string(),
            "product.catalog.mixin".to_string(),
            "account.document.import.mixin".to_string(),
        ]
    );
    assert_eq!(meta.description.as_deref(), Some("Journal Entry"));
    assert_eq!(meta.order.as_deref(), Some("date desc, name desc, invoice_date desc, id desc"));
    assert_eq!(meta.check_company_auto, Some(true));
    // `_check_document_tax_mode_set` (account_move.py:838)
    assert_eq!(meta.sql_constraints.len(), 1);
    assert_eq!(meta.sql_constraints[0].name, "_check_document_tax_mode_set");
    assert_eq!(
        meta.sql_constraints[0].message,
        "The document tax mode must be set."
    );
}

#[test]
fn test_defs_lists_account_move() {
    let names: Vec<Option<String>> = defs().iter().map(|def| def.meta().name).collect();
    assert_eq!(names, vec![Some("account.move".to_string())]);
}

#[test]
fn test_fields_are_registered_in_python_order() {
    let fields = AccountMove.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            // === Accounting fields === (account_move.py:118-200)
            "name",
            "name_placeholder",
            "ref",
            "date",
            "state",
            "move_type",
            "is_storno",
            "journal_id",
            "journal_group_id",
            "journal_company_id",
            "company_id",
            "line_ids",
            // link to the partial that created this exchange move (account_move.py:203)
            "exchange_diff_partial_ids",
            // === Payment fields === (account_move.py:210-230)
            "origin_payment_id",
            "matched_payment_ids",
            "reconciled_payment_ids",
            "payment_count",
            // === Statement fields === (account_move.py:233-242)
            "statement_line_id",
            "statement_id",
            // === Adjusting Entries fields === (account_move.py:245-267)
            "adjusting_entry_origin_move_ids",
            "adjusting_entry_origin_label",
            "adjusting_entry_origin_moves_count",
            "adjusting_entries_move_ids",
            "adjusting_entries_count",
            // === Cash basis feature fields === (account_move.py:273-294)
            "tax_cash_basis_rec_id",
            "tax_cash_basis_origin_move_id",
            "tax_cash_basis_created_move_ids",
            "always_tax_exigible",
            // === Misc fields === (account_move.py:297-359)
            "auto_post",
            "auto_post_until",
            "auto_post_origin_id",
            "hide_post_button",
            "review_state",
            "posted_before",
            "inventory_closing",
            "suitable_journal_ids",
            "highest_name",
            "made_sequence_gap",
            "show_name_warning",
            "type_name",
            "country_code",
            "account_fiscal_country_group_codes",
            "company_price_include",
            "attachment_ids",
            "audit_trail_message_ids",
            "no_followup",
            "company_vat_disabled",
            // === Hash Fields === (account_move.py:362-369)
            "restrict_mode_hash_table",
            "secure_sequence_number",
            "inalterable_hash",
            "secured",
            // === Invoice === (account_move.py:375-650)
            "invoice_line_ids",
            "invoice_date",
            "invoice_date_due",
            "delivery_date",
            "show_delivery_date",
            "taxable_supply_date",
            "show_taxable_supply_date",
            "taxable_supply_date_placeholder",
            "invoice_payment_term_id",
            "needed_terms",
            "needed_terms_dirty",
            "tax_calculation_rounding_method",
            "show_journal",
            "partner_id",
            "commercial_partner_id",
            "partner_shipping_id",
            "partner_bank_id",
            "fiscal_position_id",
            "payment_reference",
            "sanitize_payment_reference",
            "display_qr_code",
            "display_link_qr_code",
            "qr_code_method",
            "invoice_outstanding_credits_debits_widget",
            "invoice_has_outstanding",
            "invoice_payments_widget",
            "preferred_payment_method_line_id",
            "company_currency_id",
            "currency_id",
            "expected_currency_rate",
            "invoice_currency_rate",
            "direction_sign",
            "amount_untaxed",
            "amount_tax",
            "amount_total",
            "amount_residual",
            "amount_untaxed_signed",
            "amount_untaxed_in_currency_signed",
            "amount_tax_signed",
            "amount_total_signed",
            "amount_total_in_currency_signed",
            "amount_residual_signed",
            "tax_totals",
            "payment_state",
            "status_in_payment",
            "amount_total_words",
            "document_tax_mode",
            // === Reverse feature fields === (account_move.py:653-662)
            "reversed_entry_id",
            "reversal_move_ids",
            "reversal_move_count",
            // === Vendor bill fields === (account_move.py:665-675)
            "invoice_vendor_bill_id",
            "show_invoice_vendor_bill",
            "invoice_source_email",
            "invoice_partner_display_name",
            "is_manually_modified",
            "is_self_billing",
            // === Fiduciary mode fields === (account_move.py:678-686)
            "quick_edit_mode",
            "quick_edit_total_amount",
            "quick_encoding_vals",
            "document_sequence_editable",
            "set_to_review_documents",
            // === Misc Information === (account_move.py:689-770)
            "narration",
            "is_move_sent",
            "is_being_sent",
            "move_sent_values",
            "invoice_user_id",
            "import_source_attachment_id",
            "user_id",
            "invoice_origin",
            "invoice_incoterm_id",
            "incoterm_location",
            "invoice_cash_rounding_id",
            "sending_data",
            "invoice_pdf_report_id",
            "invoice_pdf_report_file",
            "invoice_incoterm_placeholder",
            // === Display purpose fields === (account_move.py:774-822)
            "invoice_filter_type_domain",
            "bank_partner_id",
            "tax_lock_date_message",
            "display_inactive_currency_warning",
            "tax_country_id",
            "tax_country_code",
            "has_reconciled_entries",
            "show_reset_to_draft_button",
            "partner_credit_warning",
            "duplicated_ref_ids",
            "has_draft_move_duplicate",
            "is_exact_move_duplicate",
            "need_cancel_request",
            "show_update_fpos",
            "payment_term_details",
            "show_payment_term_details",
            "show_discount_details",
            "abnormal_amount_warning",
            "abnormal_date_warning",
            "alerts",
            "taxes_legal_notes",
            "next_payment_date",
            "display_send_button",
            "highlight_send_button",
        ]
    );
}

#[test]
fn test_methods_are_registered_in_python_order() {
    let names: Vec<&str> = AccountMove.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            // the selection callable of `qr_code_method` (account_move.py:504)
            "_selection_qr_code_method",
            // (account_move.py:848-1053)
            "_compute_qr_code_method",
            "_compute_invoice_default_sale_person",
            "_compute_is_being_sent",
            "_compute_move_sent_values",
            "_compute_sql_move_sent_values",
            "_compute_payment_reference",
            "_compute_sanitize_payment_reference",
            "_compute_sql_sanitize_payment_reference",
            "_get_accounting_date_source",
            "_compute_date",
            "_compute_auto_post_until",
            "_compute_hide_post_button",
            "_compute_company_id",
            "_compute_journal_id",
            "_get_valid_journal_types",
            "_search_default_journal",
            "_compute_is_storno",
            "_compute_suitable_journal_ids",
            "_compute_name",
            "_compute_name_placeholder",
            "_compute_highest_name",
            "_compute_made_sequence_gap",
            "_compute_type_name",
            "_compute_secured",
            // (account_move.py:1055-1203)
            "_search_secured",
            "_compute_always_tax_exigible",
            "_compute_commercial_partner_id",
            "_compute_partner_shipping_id",
            "_compute_fiscal_position_id",
            "_compute_partner_bank_id",
            "_compute_invoice_payment_term_id",
            "_compute_invoice_date_due",
            "_compute_delivery_date",
            "_compute_show_delivery_date",
            "_compute_taxable_supply_date",
            "_compute_show_taxable_supply_date",
            "_compute_taxable_supply_date_placeholder",
            "_compute_currency_id",
            "_get_invoice_currency_rate_date",
            "_get_default_currency_rate_date",
            "_get_expected_currency_rate_at",
            "_compute_expected_currency_rate",
            "_compute_invoice_currency_rate",
            "_compute_direction_sign",
            // (account_move.py:1212-1500)
            "_compute_amount",
            "_compute_payment_state",
            "_compute_status_in_payment",
            "_compute_sql_status_in_payment",
            "_compute_payment_count",
            "_compute_adjusting_entries_count",
            "_compute_adjusting_entry_origin_moves_count",
            "_compute_adjusting_entry_origin_label",
            "_compute_needed_terms",
            "_compute_show_journal",
            // (account_move.py:1502-1581)
            "_compute_reversal_move_count",
            "_compute_payments_widget_to_reconcile_info",
            "_compute_invoice_has_outstanding",
            "_compute_preferred_payment_method_line_id",
        ]
    );
}

#[test]
fn test_payment_state_selection_matches_python() {
    // account_move.py:51-59
    assert_eq!(
        PAYMENT_STATE_SELECTION,
        [
            ("not_paid", "Not Paid"),
            ("in_payment", "In Payment"),
            ("paid", "Paid"),
            ("partial", "Partially Paid"),
            ("reversed", "Reversed"),
            ("blocked", "Blocked"),
            ("invoicing_legacy", "Invoicing App Legacy"),
        ]
    );
    // account_move.py:60-65
    assert_eq!(
        REVIEW_STATE_SELECTION,
        [
            ("todo", "To Review"),
            ("reviewed", "Reviewed"),
            ("supervised", "Supervised"),
            ("anomaly", "Anomaly"),
        ]
    );
    // the `review_state` field selection: `('no_review', ...) + REVIEW_STATE_SELECTION`
    let review_state = AccountMove
        .fields()
        .into_iter()
        .find(|f| f.name == "review_state")
        .unwrap();
    let pairs = match &review_state.args {
        odoo_orm::fields::FieldArgs::Selection {
            selection: Some(odoo_orm::fields::SelectionSpec::Static(pairs)),
            ..
        } => pairs.clone(),
        _ => Vec::new(),
    };
    assert_eq!(pairs[0], ("no_review".to_string(), "No Review".to_string()));
    assert_eq!(pairs.len(), 5);
}

#[test]
fn test_class_indexes_keep_the_python_definitions() {
    // account_move.py:824-836, in file order
    let names: Vec<&str> = CLASS_INDEXES.iter().map(|(name, _, _)| *name).collect();
    assert_eq!(
        names,
        vec![
            "_checked_idx",
            "_payment_idx",
            "_unique_name",
            "_journal_id_date_idx",
            "_journal_id_company_id_idx",
            "_made_gaps",
            "_duplicate_bills_idx",
            "_duplicate_invoices_idx",
            "_account_move_sanitize_payment_ref_idx",
        ]
    );
    let unique_name = CLASS_INDEXES.iter().find(|(name, _, _)| *name == "_unique_name");
    assert_eq!(
        unique_name.map(|(_, definition, unique)| (*unique, *definition)),
        Some((true, "(name, journal_id) WHERE (state = 'posted'AND name != '/')")),
    );
    assert_eq!(UNIQUE_NAME_INDEX_MESSAGE, "Another entry with the same name already exists.");
}

/// The class attributes of `AccountMove` carried by the meta (account_move.py:
/// 83, 90, 824-836): `_explanation`, `_rec_names_search` and the class-level
/// indexes as table objects.
#[test]
fn test_meta_carries_the_explanation_and_the_indexes() {
    let meta = AccountMove.meta();
    assert_eq!(
        meta.explanation,
        Some(
            "The core model for financial accounting (journal entries, invoices, bills). Each record represents a transaction between the company and another party, or internal financial adjustments."
                .to_string()
        )
    );
    assert_eq!(
        meta.rec_names_search,
        Some(vec!["name".to_string(), "partner_id.name".to_string(), "ref".to_string()])
    );
    let names: Vec<&str> = meta.indexes.iter().map(|index| index.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "checked_idx",
            "payment_idx",
            "unique_name",
            "journal_id_date_idx",
            "journal_id_company_id_idx",
            "made_gaps",
            "duplicate_bills_idx",
            "duplicate_invoices_idx",
            "account_move_sanitize_payment_ref_idx",
        ]
    );
    let checked_idx = meta.indexes.iter().find(|index| index.name == "checked_idx").unwrap();
    assert_eq!(checked_idx.get_definition(), "INDEX (journal_id) WHERE (review_state IN ('todo', 'anomaly'))");
    let unique_name = meta.indexes.iter().find(|index| index.name == "unique_name").unwrap();
    assert_eq!(unique_name.get_definition(), "UNIQUE INDEX (name, journal_id) WHERE (state = 'posted'AND name != '/')");
    assert_eq!(unique_name.message, UNIQUE_NAME_INDEX_MESSAGE);
}

/// The three `compute_sql=` fields (account_move.py:488, 634, 710) resolve
/// their SQL through the ORM: the `_compute_sql_*` methods take their table
/// back from a token and read the columns through the fields.
#[tokio::test]
async fn test_compute_sql_fields_produce_their_sql() {
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::query::Query;
    use odoo_orm::registry::Registry;

    // the defining class with its fields set up and its methods installed
    let mut class = ModelClass::new("account.move", AccountMove.meta());
    for field in AccountMove.fields() {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs("account.move", &name);
        class.fields.insert(name, field);
    }
    let mut id = FieldDef::id();
    id.setup_attrs("account.move", "id");
    class.fields.insert("id".into(), id);
    for method in AccountMove.methods() {
        class.methods.insert(method.name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
    }
    let mut registry = Registry::init("account_move_sql", Vec::new());
    registry.set_model("account.move", Arc::new(class));
    let recs = Environment::detached(Arc::new(registry)).model("account.move");
    let query = Query::new(Some(&recs), None, None).unwrap();
    let table = query.table();
    let alias = table.alias();

    let (sql, params) = table.get_field_sql("sanitize_payment_reference").await.unwrap().sql_tuple();
    assert_eq!(
        sql,
        format!("regexp_replace(COALESCE(\"{alias}\".\"payment_reference\", \"{alias}\".\"ref\", ''), '[^a-zA-Z0-9]', '', 'g')")
    );
    assert_eq!(params, Vec::<Value>::new());

    let (sql, params) = table.get_field_sql("move_sent_values").await.unwrap().sql_tuple();
    assert_eq!(sql, format!("CASE WHEN \"{alias}\".\"is_move_sent\" THEN 'sent' ELSE 'not_sent' END"));
    assert_eq!(params, Vec::<Value>::new());

    let (sql, params) = table.get_field_sql("status_in_payment").await.unwrap().sql_tuple();
    assert_eq!(
        sql,
        format!(
            "CASE\n            WHEN \"{alias}\".\"state\" = 'draft' THEN 'draft'\n            WHEN \"{alias}\".\"state\" = 'cancel' THEN 'cancel'\n            ELSE \"{alias}\".\"payment_state\"\n            END"
        )
    );
    // the literal arguments of the Python SQL() are inlined by `SQL::format`
    assert_eq!(params, Vec::<Value>::new());
}
