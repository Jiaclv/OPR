//! Port of `odoo/addons/account/models/account_move_line.py` lines 2919-4204
//! (unit account-mdl-account_move_line_3): the pure `_inherit =
//! 'account.move.line'` extension block — the reconciliation machinery, the
//! analytic distribution, the installments, the misc helpers, the
//! section/subsection rendering, the public actions, the product-catalog
//! extension and the hooks of this range.
//!
//! The Python class here is a pure `_inherit = 'account.move.line'`
//! continuation of `AccountMoveLine`: no field is declared in the range, only
//! methods. The *defining* part of `AccountMoveLine` (its fields and the
//! methods whose `def` lies before line 2919) is ported by the units
//! account-mdl-account_move_line / account-mdl-account_move_line_2; the struct
//! [`AccountMoveLine3`] below registers only the methods of this range through
//! `ModelMeta::extending(&["account.move.line"])`.
//!
//! Submodules, by theme (the Python order is kept inside each of them):
//! - [`helpers`]: the dynamic-call shapes, the transcribed module constants and
//!   the reconciliation-plan types;
//! - [`reconciliation`]: the plan preparation, the reconcile drivers and the
//!   exchange difference entries — Python L2920-3584;
//! - [`analytic`]: the analytic distribution validation and the analytic lines
//!   creation — Python L3590-3723;
//! - [`installments`]: `_get_installments_data` — Python L3729-3790;
//! - [`misc`]: the integrity-hash fields, the reconciled-lines lookups, the
//!   attachments, the tax exigibility domain, the EDI helpers — Python
//!   L3796-3950;
//! - [`sections`]: the section/subsection formatted lines — Python
//!   L3952-4124;
//! - [`actions`]: the public actions, the catalog extension and the hooks —
//!   Python L4130-4204.

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod account_move_line_3`, which makes
// implicit submodule resolution look next to the including file instead of
// next to this one. With the explicit paths both the unit crate and the real
// crate (`src/models.rs` doing a plain `pub mod account_move_line_3;`) resolve
// the same files.
#[path = "account_move_line_3/helpers.rs"]
pub mod helpers;
#[path = "account_move_line_3/reconciliation.rs"]
pub mod reconciliation;
#[path = "account_move_line_3/analytic.rs"]
pub mod analytic;
#[path = "account_move_line_3/installments.rs"]
pub mod installments;
#[path = "account_move_line_3/misc.rs"]
pub mod misc;
#[path = "account_move_line_3/sections.rs"]
pub mod sections;
#[path = "account_move_line_3/actions.rs"]
pub mod actions;

#[cfg(test)]
#[path = "account_move_line_3/tests.rs"]
mod tests;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

// The submodule functions are referenced below directly (`reconciliation::`,
// `analytic::`, ...): they are the children of this module, not siblings.

/// `class AccountMoveLine(models.Model)` — the part ported by this unit
/// (`account_move_line.py` lines 2919-4204). A pure `_inherit` extension: the
/// model definition (fields and the earlier methods) is registered by the
/// other account-mdl-account_move_line* units.
pub struct AccountMoveLine3;

impl ModelDef for AccountMoveLine3 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: `_inherit = 'account.move.line'` without `_name`
        ModelMeta::extending(&["account.move.line"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // --- reconciliation (reconciliation.rs) ---
            Method::new("_prepare_reconciliation_amls", reconciliation::_prepare_reconciliation_amls).model(),
            Method::new("_prepare_reconciliation_plan", reconciliation::_prepare_reconciliation_plan).model(),
            Method::new(
                "_check_amls_exigibility_for_reconciliation",
                reconciliation::_check_amls_exigibility_for_reconciliation,
            ),
            Method::new("_optimize_reconciliation_plan", reconciliation::_optimize_reconciliation_plan).model(),
            Method::new("_reconcile_pre_hook", reconciliation::_reconcile_pre_hook),
            Method::new("_reconcile_post_hook", reconciliation::_reconcile_post_hook),
            Method::new("_reconcile_plan", reconciliation::_reconcile_plan).model(),
            Method::new("_reconcile_plan_with_sync", reconciliation::_reconcile_plan_with_sync),
            Method::new("_get_exchange_journal", reconciliation::_get_exchange_journal),
            Method::new("_get_exchange_account", reconciliation::_get_exchange_account),
            Method::new(
                "_prepare_exchange_difference_move_vals",
                reconciliation::_prepare_exchange_difference_move_vals,
            ),
            Method::new(
                "_create_exchange_difference_moves",
                reconciliation::_create_exchange_difference_moves,
            )
            .model(),
            Method::new("reconcile", reconciliation::reconcile),
            Method::new("remove_move_reconcile", reconciliation::remove_move_reconcile),
            Method::new(
                "action_unreconcile_match_entries",
                reconciliation::action_unreconcile_match_entries,
            ),
            Method::new("_reconcile_marked", reconciliation::_reconcile_marked),
            Method::new("_get_matched_move_ids", reconciliation::_get_matched_move_ids),
            // --- analytic distribution (analytic.rs) ---
            Method::new("_validate_analytic_distribution", analytic::_validate_analytic_distribution),
            Method::new("_create_analytic_lines", analytic::_create_analytic_lines),
            Method::new("_prepare_analytic_lines", analytic::_prepare_analytic_lines),
            Method::new(
                "_prepare_analytic_distribution_line",
                analytic::_prepare_analytic_distribution_line,
            ),
            Method::new("_related_analytic_distribution", analytic::_related_analytic_distribution),
            Method::new("_update_analytic_distribution", analytic::_update_analytic_distribution),
            Method::new("_round_analytic_distribution_line", analytic::_round_analytic_distribution_line),
            // --- installments (installments.rs) ---
            Method::new("_get_installments_data", installments::_get_installments_data),
            // --- misc helpers (misc.rs) ---
            Method::new("_get_integrity_hash_fields", misc::_get_integrity_hash_fields),
            Method::new("_reconciled_lines", misc::_reconciled_lines),
            Method::new("_reconciled_by_number", misc::_reconciled_by_number),
            Method::new("_filter_reconciled_by_number", misc::_filter_reconciled_by_number),
            Method::new("_all_reconciled_lines", misc::_all_reconciled_lines),
            Method::new("_get_attachment_domains", misc::_get_attachment_domains),
            Method::new("_get_attachment_by_record", misc::_get_attachment_by_record).model(),
            Method::new("_get_tax_exigible_domain", misc::_get_tax_exigible_domain).model(),
            Method::new("_get_invoiced_qty_per_product", misc::_get_invoiced_qty_per_product),
            Method::new("_get_cogs_value", misc::_get_cogs_value),
            Method::new("_use_inventory_valuation", misc::_use_inventory_valuation),
            Method::new("_get_lock_date_protected_fields", misc::_get_lock_date_protected_fields),
            Method::new("get_import_templates", misc::get_import_templates).model(),
            Method::new("_prepare_edi_vals_to_export", misc::_prepare_edi_vals_to_export),
            // --- sections (sections.rs) ---
            Method::new("_check_edi_line_tax_required", sections::_check_edi_line_tax_required),
            Method::new("_get_aml_values", sections::_get_aml_values),
            Method::new("_filter_aml_lot_valuation", sections::_filter_aml_lot_valuation),
            Method::new("_get_aml_vals", sections::_get_aml_vals),
            Method::new("_get_collapsed_lines", sections::_get_collapsed_lines),
            Method::new("_get_subsection_lines", sections::_get_subsection_lines),
            Method::new("_get_detailed_lines", sections::_get_detailed_lines),
            Method::new("_get_child_lines", sections::_get_child_lines),
            Method::new("get_section_subtotal", sections::get_section_subtotal),
            Method::new("get_section_total", sections::get_section_total),
            Method::new("_get_section_lines", sections::_get_section_lines),
            // --- public actions (actions.rs) ---
            Method::new("open_reconcile_view", actions::open_reconcile_view),
            Method::new("action_open_business_doc", actions::action_open_business_doc),
            Method::new("action_automatic_entry", actions::action_automatic_entry),
            Method::new("action_add_from_catalog", actions::action_add_from_catalog),
            // --- catalog (actions.rs) ---
            Method::new("_consider_in_catalog", actions::_consider_in_catalog),
            Method::new("_get_quantity_field", actions::_get_quantity_field),
            Method::new("_get_product_uom_field", actions::_get_product_uom_field),
            Method::new("_get_catalog_unit_price", actions::_get_catalog_unit_price),
            Method::new("_can_be_unlinked_from_catalog", actions::_can_be_unlinked_from_catalog),
            // --- tooling (actions.rs) ---
            Method::new("_conditional_add_to_compute", actions::_conditional_add_to_compute),
            // --- hooks (actions.rs) ---
            Method::new("_copy_data_extend_business_fields", actions::_copy_data_extend_business_fields),
            Method::new("_get_downpayment_lines", actions::_get_downpayment_lines),
            Method::new("_get_discount_lines", actions::_get_discount_lines),
        ]
    }
}

/// The model classes of this unit, in the order of the Python file: the range
/// only extends `account.move.line`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountMoveLine3)]
}
