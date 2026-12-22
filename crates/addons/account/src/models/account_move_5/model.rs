//! The `ModelDef` of this unit: a pure `_inherit = 'account.move'` extension
//! (`account_move.py` lines 4577-6054 of the single Python class
//! `AccountMove`), registering the methods whose `def` lies in the range.
//! The method bodies live in the sibling submodules.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

use super::display_name;
use super::edi;
use super::hash;
use super::quick_edit;
use super::reconciled;
use super::recurring;
use super::reverse;
use super::taxes;

/// `class AccountMove(models.Model)` (account_move.py:81), the part of the
/// file this unit ports (lines 4577-6054): the range declares no `_name`, it
/// extends `account.move`.
pub struct AccountMove;

impl ModelDef for AccountMove {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // the class is declared once at line 81 (`_name = 'account.move'`);
        // this unit only adds methods to it.
        ModelMeta::extending(&["account.move"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the range 4577-6054 declares no field (checked by the unit's tests)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === Quick edit (quick_edit.rs) ===
            Method::new("_get_frequent_account_and_taxes", quick_edit::_get_frequent_account_and_taxes).model(),
            Method::new("_get_quick_edit_suggestions", quick_edit::_get_quick_edit_suggestions),
            Method::new(
                "_quick_edit_mode_suggest_invoice_date",
                quick_edit::_quick_edit_mode_suggest_invoice_date,
            )
            .onchange(&["quick_edit_mode", "journal_id", "company_id"]),
            Method::new(
                "_onchange_quick_edit_total_amount",
                quick_edit::_onchange_quick_edit_total_amount,
            )
            .onchange(&["quick_edit_total_amount", "partner_id"]),
            Method::new("_onchange_quick_edit_line_ids", quick_edit::_onchange_quick_edit_line_ids)
                .onchange(&["invoice_line_ids"]),
            Method::new("_check_total_amount", quick_edit::_check_total_amount),
            // === HASH (hash.rs) ===
            Method::new("_get_integrity_hash_fields", hash::_get_integrity_hash_fields),
            Method::new(
                "_get_integrity_hash_fields_and_subfields",
                hash::_get_integrity_hash_fields_and_subfields,
            ),
            Method::new("_get_move_hash_domain", hash::_get_move_hash_domain).model(),
            Method::new("_is_move_restricted", hash::_is_move_restricted).model(),
            Method::new("_hash_moves", hash::_hash_moves),
            Method::new("_get_chain_info", hash::_get_chain_info),
            Method::new("_get_chains_to_hash", hash::_get_chains_to_hash),
            Method::new("_calculate_hashes", hash::_calculate_hashes),
            // === RECURRING ENTRIES (recurring.rs) ===
            Method::new("_apply_delta_recurring_entries", recurring::_apply_delta_recurring_entries).model(),
            Method::new("_copy_recurring_entries", recurring::_copy_recurring_entries),
            Method::new(
                "_get_fields_to_copy_recurring_entries",
                recurring::_get_fields_to_copy_recurring_entries,
            ),
            // === EDI (edi.rs) ===
            Method::new("_get_import_source_attachment", edi::_get_import_source_attachment).model(),
            Method::new(
                "_should_store_import_source_attachment",
                edi::_should_store_import_source_attachment,
            ),
            Method::new("_set_import_source_attachment", edi::_set_import_source_attachment),
            Method::new("_extend_with_attachments", edi::_extend_with_attachments),
            Method::new(
                "_create_records_from_attachments_default_create_values",
                edi::_create_records_from_attachments_default_create_values,
            ),
            Method::new("_get_edi_creation", edi::_get_edi_creation),
            Method::new("_disable_discount_precision", edi::_disable_discount_precision),
            Method::new(
                "_reason_cannot_decode_has_invoice_lines",
                edi::_reason_cannot_decode_has_invoice_lines,
            ),
            Method::new(
                "_post_process_link_to_purchase_order",
                edi::_post_process_link_to_purchase_order,
            )
            .model(),
            // === BUSINESS METHODS (taxes.rs) ===
            Method::new(
                "_prepare_tax_lines_for_taxes_computation",
                taxes::_prepare_tax_lines_for_taxes_computation,
            ),
            Method::new("_prepare_invoice_aggregated_taxes", taxes::_prepare_invoice_aggregated_taxes),
            Method::new(
                "_get_invoice_counterpart_amls_for_early_payment_discount_per_payment_term_line",
                taxes::_get_invoice_counterpart_amls_for_early_payment_discount_per_payment_term_line,
            ),
            Method::new(
                "_get_invoice_counterpart_amls_for_early_payment_discount",
                taxes::_get_invoice_counterpart_amls_for_early_payment_discount,
            )
            .model(),
            Method::new("_affect_tax_report", taxes::_affect_tax_report),
            // (display_name.rs)
            Method::new("_get_move_display_name", display_name::_get_move_display_name),
            // === Reconciliation helpers (reconciled.rs) ===
            Method::new("_get_reconciled_amls", reconciled::_get_reconciled_amls),
            Method::new("_get_reconciled_payments", reconciled::_get_reconciled_payments),
            Method::new("_get_reconciled_statement_lines", reconciled::_get_reconciled_statement_lines),
            Method::new("_get_reconciled_invoices", reconciled::_get_reconciled_invoices),
            Method::new(
                "_get_all_reconciled_invoice_partials",
                reconciled::_get_all_reconciled_invoice_partials,
            ),
            Method::new("_get_reconciled_invoices_partials", reconciled::_get_reconciled_invoices_partials),
            Method::new("_get_payment_term_epd_info", reconciled::_get_payment_term_epd_info),
            Method::new(
                "_is_early_payment_discount_applied",
                reconciled::_is_early_payment_discount_applied,
            ),
            Method::new(
                "_get_reconciled_invoices_partials_for_receipt",
                reconciled::_get_reconciled_invoices_partials_for_receipt,
            ),
            // === Reversal (reverse.rs) ===
            Method::new("_reverse_moves", reverse::_reverse_moves),
            Method::new("_can_be_unlinked", reverse::_can_be_unlinked),
            Method::new("_is_protected_by_audit_trail", reverse::_is_protected_by_audit_trail),
            Method::new("_get_active_accrual_domain", reverse::_get_active_accrual_domain).model(),
            Method::new("_unlink_or_reverse", reverse::_unlink_or_reverse),
            Method::new("_get_lines_with_wrong_partner", reverse::_get_lines_with_wrong_partner),
        ]
    }
}

/// The model classes of this unit, in the order of the Python file: the range
/// extends the single class `account.move`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountMove)]
}
