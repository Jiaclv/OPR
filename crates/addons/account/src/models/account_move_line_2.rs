//! Port of `odoo/addons/account/models/account_move_line.py` lines 1464-2917
//! (unit account-mdl-account_move_line_2).
//!
//! The Python class here is a pure `_inherit = 'account.move.line'`
//! continuation of `AccountMoveLine` (whose defining part is
//! account_move_line.py L22-1462, ported by unit
//! account-mdl-account_move_line in `models/account_move_line.rs`): no field
//! is declared in the range, only methods. [`AccountMoveLine2`] below registers
//! only the methods of this range through
//! `ModelMeta::extending(&["account.move.line"])`.
//!
//! Submodules, by theme (the Python order is kept inside each of them):
//! - [`helpers`]: the dynamic-call shapes, the `_ignore_tax_lock_date` sentinel
//!   and the small shared helpers — module constants of the Python file;
//! - [`computes`]: the computes from `_compute_epd_needed` to
//!   `_search_payment_date` — Python L1464-1752;
//! - [`actions`]: the payment-registration actions — Python L1754-1775;
//! - [`inverses`]: the inverse methods — Python L1781-1854;
//! - [`checks`]: the constraint methods — Python L1860-2004;
//! - [`crud_read`]: the read/search/flush machinery — Python L2011-2079 and
//!   L2341-2355;
//! - [`crud_write`]: `default_get`, `_sanitize_vals`, `_prepare_create_values`,
//!   `_sync_invoice`, `create`, `write` — Python L2082-2339;
//! - [`unlink`]: the ondelete checks and `unlink` — Python L2357-2423;
//! - [`misc`]: the display name, the copy data, the search-panel image and the
//!   reconciliation value helpers — Python L2425-2529;
//! - [`reconcile`]: `_prepare_move_line_residual_amounts` and
//!   `_prepare_reconciliation_single_partial` — Python L2531-2917.

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod account_move_line_2`, which makes
// implicit submodule resolution look next to the including file instead of
// next to this one. With the explicit paths both the unit crate and the real
// crate (`src/models.rs` doing a plain `pub mod account_move_line_2;`) resolve
// the same files.
#[path = "account_move_line_2/helpers.rs"]
pub mod helpers;
#[path = "account_move_line_2/computes.rs"]
pub mod computes;
#[path = "account_move_line_2/actions.rs"]
pub mod actions;
#[path = "account_move_line_2/inverses.rs"]
pub mod inverses;
#[path = "account_move_line_2/checks.rs"]
pub mod checks;
#[path = "account_move_line_2/crud_read.rs"]
pub mod crud_read;
#[path = "account_move_line_2/crud_write.rs"]
pub mod crud_write;
#[path = "account_move_line_2/unlink.rs"]
pub mod unlink;
#[path = "account_move_line_2/misc.rs"]
pub mod misc;
#[path = "account_move_line_2/reconcile.rs"]
pub mod reconcile;

#[cfg(test)]
#[path = "account_move_line_2/tests.rs"]
mod tests;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

/// `class AccountMoveLine(models.Model)` — the part ported by this unit
/// (`account_move_line.py` lines 1464-2917). A pure `_inherit` extension: the
/// model definition (the fields and the earlier methods) is registered by unit
/// account-mdl-account_move_line in `models/account_move_line.rs`.
pub struct AccountMoveLine2;

impl ModelDef for AccountMoveLine2 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: `_inherit = 'account.move.line'` without `_name`
        ModelMeta::extending(&["account.move.line"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // --- computes / search (computes.rs, account_move_line.py:1464-1752) ---
            Method::new("_compute_epd_needed", computes::_compute_epd_needed).depends(&[
                "move_id.needed_terms",
                "account_id",
                "analytic_distribution",
                "tax_ids",
                "tax_tag_ids",
                "company_id",
                "price_subtotal",
            ]),
            Method::new("_compute_is_refund", computes::_compute_is_refund).depends(&[
                "move_id.move_type",
                "balance",
                "tax_repartition_line_id",
                "tax_ids",
            ]),
            Method::new("_compute_term_key", computes::_compute_term_key).depends(&["date_maturity"]),
            Method::new("_compute_analytic_distribution", computes::_compute_analytic_distribution)
                .depends(&["account_id", "partner_id", "product_id"]),
            Method::new(
                "_get_analytic_distribution_arguments",
                computes::_get_analytic_distribution_arguments,
            ),
            Method::new("_compute_payment_date", computes::_compute_payment_date)
                .depends(&["discount_date", "date_maturity"]),
            Method::new("_compute_exchange_move", computes::_compute_exchange_move)
                .depends(&["matched_debit_ids", "matched_credit_ids"]),
            Method::new("_compute_sql_payment_date", computes::_compute_sql_payment_date),
            Method::new("_compute_reconciled_lines_ids", computes::_compute_reconciled_lines_ids)
                .depends(&["matched_debit_ids", "matched_credit_ids"]),
            Method::new(
                "_compute_reconciled_lines_excluding_exchange_diff_ids",
                computes::_compute_reconciled_lines_excluding_exchange_diff_ids,
            )
            .depends(&["reconciled_lines_ids", "matched_debit_ids", "matched_credit_ids"]),
            Method::new("_compute_parent_id", computes::_compute_parent_id),
            Method::new("_compute_no_followup", computes::_compute_no_followup).depends(&["journal_id.type"]),
            Method::new("_inverse_no_followup", computes::_inverse_no_followup),
            Method::new("_search_payment_date", computes::_search_payment_date),
            // --- actions (actions.rs, account_move_line.py:1754-1775) ---
            Method::new(
                "action_payment_items_register_payment",
                actions::action_payment_items_register_payment,
            ),
            Method::new("action_register_payment", actions::action_register_payment),
            // --- inverse methods (inverses.rs, account_move_line.py:1781-1854) ---
            Method::new("_inverse_partner_id", inverses::_inverse_partner_id).onchange(&["partner_id"]),
            Method::new("_inverse_product_id", inverses::_inverse_product_id).onchange(&["product_id"]),
            // TODO: delete in master (account_move_line.py:1794)
            Method::new("_inverse_amount_currency", inverses::_inverse_amount_currency)
                .onchange(&["amount_currency", "currency_id"]),
            Method::new("_inverse_debit", inverses::_inverse_debit).onchange(&["debit"]),
            Method::new("_inverse_credit", inverses::_inverse_credit).onchange(&["credit"]),
            Method::new("_inverse_analytic_distribution", inverses::_inverse_analytic_distribution),
            Method::new("_inverse_account_id", inverses::_inverse_account_id).onchange(&["account_id"]),
            Method::new("_inverse_reconciled_lines_ids", inverses::_inverse_reconciled_lines_ids),
            // --- constraint methods (checks.rs, account_move_line.py:1860-2004) ---
            Method::new(
                "_check_constrains_account_id_journal_id",
                checks::_check_constrains_account_id_journal_id,
            ),
            Method::new("_check_off_balance", checks::_check_off_balance)
                .constrains(&["account_id", "tax_ids", "tax_line_id", "reconciled"]),
            Method::new("_check_payable_receivable", checks::_check_payable_receivable)
                .constrains(&["account_id", "display_type"]),
            Method::new("_affect_tax_report", checks::_affect_tax_report),
            Method::new("_check_tax_lock_date", checks::_check_tax_lock_date),
            Method::new("_check_reconciliation", checks::_check_reconciliation),
            Method::new("_check_caba_non_caba_shared_tags", checks::_check_caba_non_caba_shared_tags)
                .constrains(&["tax_ids", "tax_repartition_line_id"]),
            Method::new("_constrains_matching_number", checks::_constrains_matching_number).constrains(&[
                "matching_number",
                "matched_debit_ids",
                "matched_credit_ids",
                "full_reconcile_id",
            ]),
            Method::new("_constrains_deductible_percentage", checks::_constrains_deductible_percentage)
                .constrains(&["deductible_percentage"]),
            // --- CRUD/ORM: the read/search/flush machinery
            //     (crud_read.rs, account_move_line.py:2010-2079, 2341-2355) ---
            Method::new("_get_default_read_fields", crud_read::_get_default_read_fields).model(),
            Method::new("read", crud_read::read),
            Method::new("search_read", crud_read::search_read).model(),
            Method::new("invalidate_model", crud_read::invalidate_model),
            Method::new("invalidate_recordset", crud_read::invalidate_recordset),
            Method::new("_search", crud_read::_search).model(),
            Method::new("search_fetch", crud_read::search_fetch).model(),
            Method::new("_get_recon_limit_from_domain", crud_read::_get_recon_limit_from_domain),
            // --- CRUD/ORM: the create/write machinery
            //     (crud_write.rs, account_move_line.py:2081-2339) ---
            Method::new("default_get", crud_write::default_get).model(),
            Method::new("_sanitize_vals", crud_write::_sanitize_vals),
            Method::new("_prepare_create_values", crud_write::_prepare_create_values),
            // `_sync_invoice` is a `@contextmanager` (account_move_line.py:2137):
            // it takes the guarded body as a closure and cannot travel through
            // the dynamic-call convention, so it is a free function of
            // `crud_write`, not a registered method.
            Method::new("create", crud_write::create).create_multi(),
            Method::new("write", crud_write::write),
            Method::new("_parse_flush_fnames", crud_read::_parse_flush_fnames),
            Method::new("flush_recordset", crud_read::flush_recordset),
            Method::new("flush_model", crud_read::flush_model),
            Method::new("_valid_field_parameter", crud_read::_valid_field_parameter),
            // --- ondelete checks and unlink (unlink.rs, account_move_line.py:2357-2423) ---
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_posted", unlink::_unlink_except_posted).ondelete(false),
            // @api.ondelete(at_uninstall=False)
            Method::new("_prevent_automatic_line_deletion", unlink::_prevent_automatic_line_deletion)
                .ondelete(false),
            // @api.ondelete(at_uninstall=False) — hashed entries are legally
            // required to not be deleted.
            Method::new("_except_hashed_entry_lines", unlink::_except_hashed_entry_lines).ondelete(false),
            Method::new("unlink", unlink::unlink),
            // --- misc (misc.rs, account_move_line.py:2425-2529) ---
            Method::new("_format_aml_name", misc::_format_aml_name).model(),
            Method::new("_compute_display_name", misc::_compute_display_name)
                .depends(&["move_id", "ref", "product_id"]),
            Method::new("_compute_has_invalid_analytics", misc::_compute_has_invalid_analytics).depends(&[
                "account_id",
                "company_id",
                "move_id",
                "product_id",
                "display_type",
                "analytic_distribution",
            ]),
            Method::new("copy_data", misc::copy_data),
            Method::new("_search_panel_domain_image", misc::_search_panel_domain_image),
            Method::new("is_payment", misc::is_payment).model(),
            Method::new(
                "_get_reconciliation_aml_field_value",
                misc::_get_reconciliation_aml_field_value,
            ),
            // --- reconciliation (reconcile.rs, account_move_line.py:2531-2917) ---
            Method::new("_prepare_move_line_residual_amounts", reconcile::_prepare_move_line_residual_amounts)
                .model(),
            Method::new(
                "_prepare_reconciliation_single_partial",
                reconcile::_prepare_reconciliation_single_partial,
            )
            .model(),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python file: the
/// range only continues `account.move.line` (the defining part is ported by
/// unit account-mdl-account_move_line).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountMoveLine2)]
}
