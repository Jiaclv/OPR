//! Port of `odoo/addons/account/models/account_move.py` lines 1583-3076
//! (unit account-mdl-account_move_3): the payments widget, the preparation of
//! the base/tax lines for the taxes computation, the tax totals and the
//! payment-term details, the display computes, the duplicate-reference
//! machinery, the alerts, the search/inverse/onchange methods and the
//! constraint checks of this range.
//!
//! The Python class here is a pure `_inherit = 'account.move'` continuation of
//! `AccountMove`: no field is declared in the range, only methods. The
//! *defining* part of `AccountMove` (its fields and the methods whose `def`
//! lies before line 1583) is ported by unit account-mdl-account_move_2 in
//! `models/account_move_2.rs`; [`AccountMove3`] below registers only the
//! methods of this range through `ModelMeta::extending(&["account.move"])`.
//!
//! Submodules, by theme (the Python order is kept inside each of them):
//! - [`helpers`]: small shared helpers (dynamic-call shapes, `formatLang`,
//!   `format_date`, consecutive `groupby`);
//! - [`payments_widget`]: the `invoice_payments_widget` computes —
//!   Python L1583-1676;
//! - [`taxes`]: the `_prepare_*_for_taxes_computation` family, the tax totals
//!   and the payment-term details — Python L1678-1996;
//! - [`compute_display`]: the cancel-request/vendor-bill/narration/credit
//!   warning/quick-edit computes — Python L1998-2192;
//! - [`duplicates`]: the duplicated-reference detection — Python L2194-2344;
//! - [`compute_misc`]: the remaining computes, `_get_alerts` and the two
//!   search methods — Python L2346-2712;
//! - [`inverses`]: the inverse methods — Python L2718-2825;
//! - [`onchanges`]: the onchange methods — Python L2831-2962;
//! - [`checks`]: `_check_balanced`/`_get_unbalanced_moves` and the constraint
//!   methods — Python L2968-3076.

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod account_move_3`, which makes implicit
// submodule resolution look next to the including file instead of next to this
// one. With the explicit paths both the unit crate and the real crate
// (`src/models.rs` doing a plain `pub mod account_move_3;`) resolve the same
// files.
#[path = "account_move_3/helpers.rs"]
pub mod helpers;
#[path = "account_move_3/payments_widget.rs"]
pub mod payments_widget;
#[path = "account_move_3/taxes.rs"]
pub mod taxes;
#[path = "account_move_3/compute_display.rs"]
pub mod compute_display;
#[path = "account_move_3/duplicates.rs"]
pub mod duplicates;
#[path = "account_move_3/compute_misc.rs"]
pub mod compute_misc;
#[path = "account_move_3/inverses.rs"]
pub mod inverses;
#[path = "account_move_3/onchanges.rs"]
pub mod onchanges;
#[path = "account_move_3/checks.rs"]
pub mod checks;

#[cfg(test)]
#[path = "account_move_3/tests.rs"]
mod tests;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

/// `class AccountMove(models.Model)` — the part ported by this unit
/// (`account_move.py` lines 1583-3076). A pure `_inherit` extension: the model
/// definition (fields and the earlier methods) is registered by unit
/// account-mdl-account_move_2 in `models/account_move_2.rs`.
pub struct AccountMove3;

impl ModelDef for AccountMove3 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: `_inherit = 'account.move'` without `_name`
        ModelMeta::extending(&["account.move"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // --- payments widget (payments_widget.rs) ---
            Method::new(
                "_prepare_payments_widget_reconciled_info",
                payments_widget::_prepare_payments_widget_reconciled_info,
            ),
            Method::new(
                "_compute_payments_widget_reconciled_info",
                payments_widget::_compute_payments_widget_reconciled_info,
            )
            .depends(&["move_type", "line_ids.amount_residual"])
            .depends_context(&["uid"]),
            // --- taxes computation (taxes.rs) ---
            Method::new(
                "_get_product_base_line_currency_rate",
                taxes::_get_product_base_line_currency_rate,
            ),
            Method::new(
                "_prepare_product_base_line_for_taxes_computation",
                taxes::_prepare_product_base_line_for_taxes_computation,
            ),
            Method::new(
                "_prepare_epd_base_line_for_taxes_computation",
                taxes::_prepare_epd_base_line_for_taxes_computation,
            ),
            Method::new(
                "_prepare_epd_base_lines_for_taxes_computation_from_base_lines",
                taxes::_prepare_epd_base_lines_for_taxes_computation_from_base_lines,
            ),
            Method::new(
                "_prepare_cash_rounding_base_line_for_taxes_computation",
                taxes::_prepare_cash_rounding_base_line_for_taxes_computation,
            ),
            Method::new(
                "_prepare_tax_line_for_taxes_computation",
                taxes::_prepare_tax_line_for_taxes_computation,
            ),
            Method::new(
                "_prepare_non_deductible_base_line_for_taxes_computation",
                taxes::_prepare_non_deductible_base_line_for_taxes_computation,
            ),
            Method::new(
                "_prepare_non_deductible_base_lines_for_taxes_computation_from_base_lines",
                taxes::_prepare_non_deductible_base_lines_for_taxes_computation_from_base_lines,
            ),
            Method::new("_get_rounded_base_and_tax_lines", taxes::_get_rounded_base_and_tax_lines),
            Method::new("_compute_tax_totals", taxes::_compute_tax_totals)
                .depends_context(&["lang"])
                .depends(&[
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
                ]),
            Method::new("_compute_payment_term_details", taxes::_compute_payment_term_details)
                .depends(&["show_payment_term_details"]),
            Method::new(
                "_compute_show_payment_term_details",
                taxes::_compute_show_payment_term_details,
            )
            .depends(&["move_type", "payment_state", "invoice_payment_term_id"]),
            // --- display computes (compute_display.rs) ---
            Method::new("_need_cancel_request", compute_display::_need_cancel_request),
            Method::new("_compute_need_cancel_request", compute_display::_compute_need_cancel_request)
                .depends(&["country_code"]),
            Method::new(
                "_compute_show_invoice_vendor_bill",
                compute_display::_compute_show_invoice_vendor_bill,
            )
            .depends(&["state", "move_type"]),
            Method::new(
                "_compute_invoice_partner_display_info",
                compute_display::_compute_invoice_partner_display_info,
            )
            .depends(&["partner_id", "invoice_source_email", "partner_id.complete_name"]),
            Method::new(
                "_compute_invoice_filter_type_domain",
                compute_display::_compute_invoice_filter_type_domain,
            )
            .depends(&["move_type"]),
            Method::new("_compute_bank_partner_id", compute_display::_compute_bank_partner_id)
                .depends(&["commercial_partner_id", "company_id", "move_type"]),
            Method::new(
                "_compute_tax_lock_date_message",
                compute_display::_compute_tax_lock_date_message,
            )
            .depends(&[
                "date",
                "line_ids.debit",
                "line_ids.credit",
                "line_ids.tax_line_id",
                "line_ids.tax_ids",
                "line_ids.tax_tag_ids",
                "invoice_line_ids.debit",
                "invoice_line_ids.credit",
                "invoice_line_ids.tax_line_id",
                "invoice_line_ids.tax_ids",
                "invoice_line_ids.tax_tag_ids",
            ]),
            Method::new(
                "_compute_display_inactive_currency_warning",
                compute_display::_compute_display_inactive_currency_warning,
            )
            .depends(&["currency_id"]),
            Method::new("_compute_tax_country_id", compute_display::_compute_tax_country_id)
                .depends(&[
                    "company_id.account_fiscal_country_id",
                    "fiscal_position_id",
                    "fiscal_position_id.country_id",
                    "fiscal_position_id.foreign_vat",
                ]),
            Method::new("_compute_tax_country_code", compute_display::_compute_tax_country_code)
                .depends(&["tax_country_id"]),
            Method::new(
                "_compute_has_reconciled_entries",
                compute_display::_compute_has_reconciled_entries,
            )
            .depends(&["line_ids"]),
            Method::new(
                "_compute_show_reset_to_draft_button",
                compute_display::_compute_show_reset_to_draft_button,
            )
            .depends(&["state", "inalterable_hash"]),
            // EXTENDS portal portal.mixin
            Method::new("_compute_access_url", compute_display::_compute_access_url),
            Method::new("_compute_narration", compute_display::_compute_narration).depends(&[
                "move_type",
                "partner_id",
                "company_id",
            ]),
            Method::new("_inverse_narration", compute_display::_inverse_narration),
            Method::new(
                "_get_partner_credit_warning_exclude_amount",
                compute_display::_get_partner_credit_warning_exclude_amount,
            ),
            Method::new(
                "_compute_partner_credit_warning",
                compute_display::_compute_partner_credit_warning,
            )
            .depends(&["company_id", "partner_id", "tax_totals", "currency_id"]),
            Method::new(
                "_build_credit_warning_message",
                compute_display::_build_credit_warning_message,
            ),
            Method::new("_compute_quick_edit_mode", compute_display::_compute_quick_edit_mode)
                .depends(&["journal_id.type", "company_id"]),
            Method::new(
                "_compute_quick_encoding_vals",
                compute_display::_compute_quick_encoding_vals,
            )
            .depends(&["quick_edit_total_amount", "invoice_line_ids.price_total", "tax_totals"]),
            // --- duplicated references (duplicates.rs) ---
            // `@api.depends(lambda self: self._duplicated_ref_ids_depends())`:
            // the port flattens the callable to its (constant) result.
            Method::new("_compute_duplicated_ref_ids", duplicates::_compute_duplicated_ref_ids)
                .depends(&["ref", "move_type", "partner_id", "invoice_date", "tax_totals", "currency_id"]),
            Method::new("_duplicated_ref_ids_depends", duplicates::_duplicated_ref_ids_depends),
            Method::new("_fetch_duplicate_reference", duplicates::_fetch_duplicate_reference),
            Method::new(
                "_get_duplicate_ref_sql_conditions",
                duplicates::_get_duplicate_ref_sql_conditions,
            ),
            Method::new(
                "_compute_duplicate_move_status",
                duplicates::_compute_duplicate_move_status,
            )
            .depends(&["duplicated_ref_ids"]),
            // --- remaining computes, alerts, search (compute_misc.rs) ---
            Method::new("_compute_display_qr_code", compute_misc::_compute_display_qr_code)
                .depends(&["company_id"]),
            Method::new("_compute_display_link_qr_code", compute_misc::_compute_display_link_qr_code)
                .depends(&["company_id"]),
            Method::new("_compute_amount_total_words", compute_misc::_compute_amount_total_words)
                .depends(&["amount_total", "currency_id"]),
            Method::new("_compute_incoterm", compute_misc::_compute_incoterm).depends(&[
                "company_id",
                "move_type",
            ]),
            Method::new("_compute_linked_attachment_id", compute_misc::_compute_linked_attachment_id),
            Method::new("_compute_incoterm_location", compute_misc::_compute_incoterm_location),
            Method::new(
                "_compute_invoice_incoterm_placeholder",
                compute_misc::_compute_invoice_incoterm_placeholder,
            )
            .depends(&["company_id.incoterm_id"]),
            Method::new("_compute_abnormal_warnings", compute_misc::_compute_abnormal_warnings)
                .depends(&["partner_id", "invoice_date", "amount_total"]),
            Method::new("_compute_alerts", compute_misc::_compute_alerts).depends(&[
                "state",
                "invoice_line_ids",
                "tax_lock_date_message",
                "auto_post",
                "auto_post_until",
                "is_being_sent",
                "partner_credit_warning",
                "abnormal_amount_warning",
                "abnormal_date_warning",
            ]),
            Method::new("_compute_taxes_legal_notes", compute_misc::_compute_taxes_legal_notes)
                .depends(&["line_ids.tax_ids"])
                .depends_context(&["lang"]),
            Method::new("_compute_next_payment_date", compute_misc::_compute_next_payment_date)
                .depends(&["line_ids.payment_date", "line_ids.reconciled"]),
            Method::new("_compute_display_send_button", compute_misc::_compute_display_send_button)
                .depends(&["move_type", "state"]),
            Method::new(
                "_compute_highlight_send_button",
                compute_misc::_compute_highlight_send_button,
            )
            .depends(&["is_being_sent", "invoice_pdf_report_id"]),
            Method::new(
                "_compute_reconciled_payment_ids",
                compute_misc::_compute_reconciled_payment_ids,
            )
            .depends(&[
                "line_ids.matched_debit_ids",
                "line_ids.matched_credit_ids",
                "matched_payment_ids",
                "matched_payment_ids.state",
            ]),
            Method::new("_search_next_payment_date", compute_misc::_search_next_payment_date),
            Method::new("_compute_no_followup", compute_misc::_compute_no_followup).depends(&[
                "line_ids.no_followup",
            ]),
            Method::new("_inverse_no_followup", compute_misc::_inverse_no_followup),
            Method::new("_compute_document_tax_mode", compute_misc::_compute_document_tax_mode)
                .depends(&["company_id", "move_type"]),
            Method::new(
                "_compute_invoice_cash_rounding_id",
                compute_misc::_compute_invoice_cash_rounding_id,
            )
            .depends(&["currency_id", "partner_id.category_id", "preferred_payment_method_line_id"]),
            Method::new("_get_alerts", compute_misc::_get_alerts),
            Method::new("_search_reconciled_payment_ids", compute_misc::_search_reconciled_payment_ids),
            // --- inverse methods (inverses.rs) ---
            Method::new("_inverse_delivery_date", inverses::_inverse_delivery_date),
            Method::new("_inverse_tax_totals", inverses::_inverse_tax_totals),
            Method::new("_inverse_amount_total", inverses::_inverse_amount_total),
            Method::new("_inverse_partner_id", inverses::_inverse_partner_id)
                .onchange(&["partner_id"]),
            Method::new("_inverse_company_id", inverses::_inverse_company_id)
                .onchange(&["company_id"]),
            Method::new("_inverse_currency_id", inverses::_inverse_currency_id)
                .onchange(&["currency_id"]),
            Method::new("_inverse_journal_id", inverses::_inverse_journal_id)
                .onchange(&["journal_id"]),
            Method::new("_inverse_payment_reference", inverses::_inverse_payment_reference)
                .onchange(&["payment_reference"]),
            Method::new(
                "_inverse_invoice_payment_term_id",
                inverses::_inverse_invoice_payment_term_id,
            )
            .onchange(&["invoice_payment_term_id"]),
            Method::new("_inverse_name", inverses::_inverse_name),
            // --- onchange methods (onchanges.rs) ---
            Method::new("_onchange_date", onchanges::_onchange_date).onchange(&["date"]),
            Method::new("_onchange_invoice_vendor_bill", onchanges::_onchange_invoice_vendor_bill)
                .onchange(&["invoice_vendor_bill_id"]),
            Method::new(
                "_onchange_fpos_id_show_update_fpos",
                onchanges::_onchange_fpos_id_show_update_fpos,
            )
            .onchange(&["fiscal_position_id"]),
            Method::new("_onchange_partner_id", onchanges::_onchange_partner_id)
                .onchange(&["partner_id"]),
            Method::new("_onchange_name_warning", onchanges::_onchange_name_warning).onchange(&[
                "name",
                "highest_name",
            ]),
            Method::new("_onchange_journal_id", onchanges::_onchange_journal_id)
                .onchange(&["journal_id"]),
            Method::new("_onchange_document_tax_mode", onchanges::_onchange_document_tax_mode)
                .onchange(&["document_tax_mode"]),
            Method::new(
                "_onchange_ineffective_cash_rounding",
                onchanges::_onchange_ineffective_cash_rounding,
            )
            .onchange(&["invoice_cash_rounding_id", "tax_totals"]),
            // --- constraint methods (checks.rs) ---
            Method::new("_check_balanced", checks::_check_balanced),
            Method::new("_get_unbalanced_moves", checks::_get_unbalanced_moves),
            Method::new("_check_fiscal_lock_dates", checks::_check_fiscal_lock_dates),
            Method::new(
                "_require_bill_date_for_autopost",
                checks::_require_bill_date_for_autopost,
            )
            .constrains(&["auto_post", "invoice_date"]),
            Method::new("_check_journal_move_type", checks::_check_journal_move_type).constrains(&[
                "journal_id",
                "move_type",
            ]),
            Method::new("_validate_taxes_country", checks::_validate_taxes_country).constrains(&[
                "line_ids",
                "fiscal_position_id",
                "company_id",
            ]),
            Method::new("_check_invoice_currency_rate", checks::_check_invoice_currency_rate)
                .constrains(&["invoice_currency_rate"]),
            Method::new("_check_statement_journal", checks::_check_statement_journal)
                .constrains(&["journal_id"]),
        ]
    }
}

/// The model classes of this unit, in the order of the Python file: the range
/// only extends `account.move`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountMove3)]
}
