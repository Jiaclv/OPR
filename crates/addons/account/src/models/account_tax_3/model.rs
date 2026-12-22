//! The `ModelDef` of this unit: a pure `_inherit = 'account.tax'` extension
//! (`account_tax.py` lines 1551-3053 of the single Python class `AccountTax`,
//! declared once at line 54), registering the methods whose `def` lies in the
//! range. Every one of them is `@api.model`. The method bodies live in the
//! sibling submodules.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

use super::accounting_data;
use super::aggregate;
use super::base_lines;
use super::grouping_keys;
use super::rounding;
use super::tax_details;
use super::tax_totals;

/// `class AccountTax(models.Model)` (account_tax.py:54), the part of the file
/// this unit ports (lines 1551-3053): the range declares no `_name`, it
/// extends `account.tax`.
pub struct AccountTax;

impl ModelDef for AccountTax {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // the class is declared once at line 54 (`_name = 'account.tax'`);
        // this unit only adds methods to it.
        ModelMeta::extending(&["account.tax"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the range 1551-3053 declares no field (checked by the unit's tests)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === BASE LINES (base_lines.rs) ===
            Method::new("_turn_base_lines_is_refund_flag_off", base_lines::_turn_base_lines_is_refund_flag_off).model(),
            Method::new("_get_base_line_field_value_from_record", base_lines::_get_base_line_field_value_from_record).model(),
            Method::new("_prepare_base_line_for_taxes_computation", base_lines::_prepare_base_line_for_taxes_computation).model(),
            Method::new("_prepare_tax_line_for_taxes_computation", base_lines::_prepare_tax_line_for_taxes_computation).model(),
            // === TAX DETAILS (tax_details.rs) ===
            Method::new("_add_tax_details_in_base_line", tax_details::_add_tax_details_in_base_line).model(),
            Method::new("_add_tax_details_in_base_lines", tax_details::_add_tax_details_in_base_lines).model(),
            // === ROUNDING (rounding.rs) ===
            Method::new("_normalize_target_factors", rounding::_normalize_target_factors).model(),
            Method::new("_distribute_delta_amount_smoothly", rounding::_distribute_delta_amount_smoothly).model(),
            Method::new("_round_tax_details_tax_amounts", rounding::_round_tax_details_tax_amounts).model(),
            Method::new("_round_tax_details_base_lines", rounding::_round_tax_details_base_lines).model(),
            Method::new(
                "_round_tax_details_tax_amounts_from_tax_lines",
                rounding::_round_tax_details_tax_amounts_from_tax_lines,
            )
            .model(),
            Method::new("_round_base_lines_tax_details", rounding::_round_base_lines_tax_details).model(),
            // === GROUPING KEYS (grouping_keys.rs) ===
            Method::new("_prepare_base_line_grouping_key", grouping_keys::_prepare_base_line_grouping_key).model(),
            Method::new(
                "_prepare_base_line_tax_repartition_grouping_key",
                grouping_keys::_prepare_base_line_tax_repartition_grouping_key,
            )
            .model(),
            Method::new("_prepare_tax_line_repartition_grouping_key", grouping_keys::_prepare_tax_line_repartition_grouping_key).model(),
            // === ACCOUNTING DATA (accounting_data.rs) ===
            Method::new(
                "_add_accounting_data_to_base_line_tax_details",
                accounting_data::_add_accounting_data_to_base_line_tax_details,
            )
            .model(),
            Method::new(
                "_add_accounting_data_in_base_lines_tax_details",
                accounting_data::_add_accounting_data_in_base_lines_tax_details,
            )
            .model(),
            // === AGGREGATOR (aggregate.rs) ===
            Method::new("_aggregate_base_line_tax_details", aggregate::_aggregate_base_line_tax_details).model(),
            Method::new("_aggregate_base_lines_tax_details", aggregate::_aggregate_base_lines_tax_details).model(),
            Method::new(
                "_aggregate_base_lines_aggregated_values",
                aggregate::_aggregate_base_lines_aggregated_values,
            )
            .model(),
            // === TAX TOTALS SUMMARY (tax_totals.rs) ===
            Method::new("_get_tax_totals_summary", tax_totals::_get_tax_totals_summary).model(),
        ]
    }
}

/// The model classes of this unit, in the order of the Python file: the range
/// extends the single class `account.tax`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountTax)]
}
