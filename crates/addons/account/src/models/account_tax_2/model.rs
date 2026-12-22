//! The `ModelDef` of this unit: the `account.tax` part of
//! `account_tax.py` lines 54-1549 — the field declarations (lines 63-217)
//! and the registration of the methods whose `def` lies in lines 219-1549.
//! The method bodies live in the sibling submodules.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DefaultFn, FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use super::base_line;
use super::compute;
use super::constrains;
use super::crud;
use super::name_search;
use super::static_selection;
use super::tax_computation;

/// `class AccountTax(models.Model)` (account_tax.py:54): the taxes of the
/// accounting, the part of the file this unit ports (lines 54-1549).
pub struct AccountTax;

impl ModelDef for AccountTax {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // The class statement of the Python class lies in this unit's range
        // (account_tax.py:54-61): `_name = 'account.tax'`,
        // `_inherit = ['mail.thread']`, `_description = 'Tax'`,
        // `_order = 'sequence,id'`, `_check_company_auto = True`,
        // `_rec_names_search = ('name', 'description', 'invoice_label')` and
        // `_check_company_domain = models.check_company_domain_parent_of`.
        // The task assigns the defining `ModelDef` to unit
        // account-mdl-account_tax (its plan range is lines 1-51), so this
        // unit is the pure extension the task describes.
        // INTEGRATION: register the defining meta on the defining unit (the
        // name, the `mail.thread` inherit, the description, the order,
        // `_rec_names_search` and `_check_company_auto`) — see the status
        // file; until then no unit defines `account.tax`.
        ModelMeta::extending(&["account.tax"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // === Fields (account_tax.py:63-217) ===
            FieldDef::char("name").string("Tax Name").required(true).translate(true).tracking(true),
            FieldDef::selection("type_tax_use", static_selection(super::TYPE_TAX_USE))
                .string("Tax Type")
                .required(true)
                .default(v!("sale"))
                .tracking(true)
                .help("Determines where the tax is selectable. Note: 'None' means a tax can't be used by itself, however it can still be used in a group. 'adjustment' is used to perform tax adjustment."),
            FieldDef::selection("tax_scope", static_selection(&[("service", "Services"), ("consu", "Goods")]))
                .string("Tax Scope"),
            FieldDef::selection(
                "amount_type",
                static_selection(&[
                    ("group", "Group of Taxes"),
                    ("fixed", "Fixed"),
                    ("percent", "Percentage"),
                    ("division", "Percentage Tax Included"),
                ]),
            )
            .string("Tax Computation")
            .required(true)
            .default(v!("percent"))
            .tracking(true)
            .help(
                "\n    - Group of Taxes: The tax is a set of sub taxes.\n    \
                 - Fixed: The tax amount stays the same whatever the price.\n    \
                 - Percentage: The tax amount is a % of the price:\n        \
                 e.g 100 * (1 + 10%) = 110 (not price included)\n        \
                 e.g 110 / (1 + 10%) = 100 (price included)\n    \
                 - Percentage Tax Included: The tax amount is a division of the price:\n        \
                 e.g 180 / (1 - 10%) = 200 (not price included)\n        \
                 e.g 200 * (1 - 10%) = 180 (price included)\n        ",
            ),
            FieldDef::many2many(
                "fiscal_position_ids",
                "account.fiscal.position",
                "account_fiscal_position_account_tax_rel",
                "account_tax_id",
                "account_fiscal_position_id",
            ),
            FieldDef::many2many("original_tax_ids", "account.tax", "account_tax_alternatives", "dest_tax_id", "src_tax_id")
                .string("Replaces")
                .copy(false)
                // `domain="""[('type_tax_use', '=', type_tax_use),
                // ('is_domestic', '=', True)]"""` — the client-side expression
                .domain("[('type_tax_use', '=', type_tax_use), ('is_domestic', '=', True)]")
                .ondelete("cascade")
                .help("List of taxes to replace when applying any of the stipulated fiscal positions."),
            // column1/column2 swapped: the same relation seen from the other
            // side (`account_tax.py:99-106`)
            FieldDef::many2many("replacing_tax_ids", "account.tax", "account_tax_alternatives", "src_tax_id", "dest_tax_id")
                .readonly(true)
                .string("Replaced by"),
            FieldDef::boolean("display_alternative_taxes_field").compute("_compute_display_alternative_taxes_field"),
            FieldDef::boolean("is_domestic").compute("_compute_is_domestic").store(true).precompute(true),
            FieldDef::boolean("active").default(v!(true)).help("Set active to false to hide the tax without removing it."),
            // `default=lambda self: self.env.company` — the default closure
            // carries the company id (the port's field defaults are values)
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .required(true)
                .readonly(true)
                .default(default_company_id()),
            FieldDef::many2many("children_tax_ids", "account.tax", "account_tax_filiation_rel", "parent_tax", "child_tax")
                .check_company(true)
                .string("Children Taxes"),
            FieldDef::integer("sequence")
                .required(true)
                .default(v!(1))
                .help("The sequence field is used to define order in which the tax lines are applied."),
            FieldDef::float("amount").required(true).digits((16, 4)).default(v!(0.0)).tracking(true),
            // `translate=html_translate` — odoo.tools.translate is not ported
            // yet; the port keeps whole-value translation (fields.rs
            // `setup_attrs` warns for exactly this case)
            FieldDef::html("description").string("Description").translate(true),
            FieldDef::char("invoice_label").string("Label on Invoices").translate(true),
            FieldDef::char("tax_label").compute("_compute_tax_label"),
            FieldDef::boolean("price_include")
                .compute("_compute_price_include")
                .search("_search_price_include")
                .help("Determines whether the price you use on the product and invoices includes this tax."),
            // `fields.Selection(related="company_id.account_price_include")`:
            // the selection list comes from the related field at setup
            FieldDef::selection("company_price_include", SelectionSpec::Static(Vec::new()))
                .related("company_id.account_price_include"),
            FieldDef::selection(
                "price_include_override",
                static_selection(&[("tax_included", "Tax Included"), ("tax_excluded", "Tax Excluded")]),
            )
            .string("Included in Price")
            .tracking(true)
            .help("Overrides the Company's default on whether the price you use on the product and invoices includes this tax."),
            FieldDef::boolean("include_base_amount")
                .string("Affect Base of Subsequent Taxes")
                .default(v!(false))
                .tracking(true)
                .help("If set, taxes with a higher sequence than this one will be affected by it, provided they accept it."),
            FieldDef::boolean("is_base_affected")
                .string("Base Affected by Previous Taxes")
                .default(v!(true))
                .tracking(true)
                .help("If set, taxes with a lower sequence might affect this one, provided they try to do it."),
            FieldDef::boolean("analytic")
                .string("Include in Analytic Cost")
                .help("If set, the amount computed by this tax will be assigned to the same analytic account as the invoice line (if any)"),
            FieldDef::many2one("tax_group_id", "account.tax.group")
                .string("Tax Group")
                .compute("_compute_tax_group_id")
                .inverse("_inverse_tax_group_id")
                .readonly(false)
                .store(true)
                .required(true)
                .precompute(true)
                .domain("[('country_id', 'in', (country_id, False))]"),
            // Technical field to make the 'tax_exigibility' field invisible if
            // the same named field is set to false in 'res.company' model
            FieldDef::boolean("hide_tax_exigibility")
                .string("Hide Use Cash Basis Option")
                .related("company_id.tax_exigibility")
                .readonly(true),
            FieldDef::selection(
                "tax_exigibility",
                static_selection(&[("on_invoice", "Based on Invoice"), ("on_payment", "Based on Payment")]),
            )
            .string("Tax Exigibility")
            .default(v!("on_invoice"))
            .help("Based on Invoice: the tax is due as soon as the invoice is validated.\nBased on Payment: the tax is due as soon as the payment of the invoice is received."),
            FieldDef::many2one("cash_basis_transition_account_id", "account.account")
                .string("Cash Basis Transition Account")
                .check_company(true)
                .domain("[('account_type', 'not in', ('asset_receivable', 'liability_payable'))]")
                .help("Account used to transition the tax amount for cash basis taxes. It will contain the tax amount as long as the original invoice has not been reconciled ; at reconciliation, this amount cancelled on this account and put on the regular tax account."),
            FieldDef::one2many("invoice_repartition_line_ids", "account.tax.repartition.line", "tax_id")
                .string("Distribution for Invoices")
                .compute("_compute_invoice_repartition_line_ids")
                .store(true)
                .readonly(false)
                .domain(v!([v!(["document_type", "=", "invoice"])]))
                .help("Distribution when the tax is used on an invoice"),
            FieldDef::one2many("refund_repartition_line_ids", "account.tax.repartition.line", "tax_id")
                .string("Distribution for Refund Invoices")
                .compute("_compute_refund_repartition_line_ids")
                .store(true)
                .readonly(false)
                .domain(v!([v!(["document_type", "=", "refund"])]))
                .help("Distribution when the tax is used on a refund"),
            FieldDef::one2many("repartition_line_ids", "account.tax.repartition.line", "tax_id")
                .string("Distribution")
                .copy(true),
            FieldDef::many2one("country_id", "res.country")
                .string("Country")
                .compute("_compute_country_id")
                .readonly(false)
                .store(true)
                .required(true)
                .precompute(true)
                .help("The country for which this tax is applicable."),
            FieldDef::char("country_code").related("country_id.code").readonly(true),
            FieldDef::char("company_country_code")
                .related("company_id.account_fiscal_country_id.code")
                .string("Fiscal Country Code of the Company"),
            FieldDef::boolean("is_used").string("Tax used").compute("_compute_is_used"),
            FieldDef::char("repartition_lines_str")
                .string("Repartition Lines")
                .tracking(true)
                .compute("_compute_repartition_lines_str"),
            FieldDef::html("invoice_legal_notes")
                .string("Legal Notes")
                .translate(true)
                .help("Legal mentions that have to be printed on the invoices."),
            // Technical field depicting if the tax has at least one repartition
            // line with a percentage below 0. Used for the taxes computation to
            // manage the reverse charge taxes having a repartition +100 -100.
            FieldDef::boolean("has_negative_factor").compute("_compute_has_negative_factor"),
            FieldDef::float("non_deductible_amount").compute("_compute_non_deductible_amount"),
            FieldDef::many2many(
                "account_move_line_ids",
                "account.move.line",
                "account_move_line_account_tax_rel",
                "account_tax_id",
                "account_move_line_id",
            )
            .copy(false)
            .readonly(true),
            FieldDef::many2many(
                "account_reconcile_model_line_ids",
                "account.reconcile.model.line",
                "account_reconcile_model_line_account_tax_rel",
                "account_tax_id",
                "account_reconcile_model_line_id",
            )
            .copy(false)
            .readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === Constraints (constrains.rs) ===
            Method::new("_constrains_name", constrains::_constrains_name).constrains(&[
                "company_id",
                "name",
                "type_tax_use",
                "tax_scope",
                "country_id",
            ]),
            Method::new("validate_tax_group_id", constrains::validate_tax_group_id).constrains(&["tax_group_id"]),
            Method::new("_check_default_taxes", constrains::_check_default_taxes).constrains(&["type_tax_use", "company_id"]),
            // === name_search rewriting (name_search.rs) ===
            Method::new("name_search", name_search::name_search).model().readonly(),
            // === Computed fields (compute.rs) ===
            Method::new("_compute_country_id", compute::_compute_country_id).depends(&["company_id"]),
            Method::new("_compute_tax_group_id", compute::_compute_tax_group_id).depends(&["company_id", "country_id"]),
            Method::new("_inverse_tax_group_id", compute::_inverse_tax_group_id),
            Method::new("_compute_price_include", compute::_compute_price_include).depends(&["price_include_override"]),
            Method::new("_search_price_include", compute::_search_price_include),
            Method::new("_compute_is_domestic", compute::_compute_is_domestic).depends(&[
                "company_id",
                "company_id.domestic_fiscal_position_id",
                "fiscal_position_ids",
            ]),
            Method::new("_compute_display_alternative_taxes_field", compute::_compute_display_alternative_taxes_field)
                .depends(&["fiscal_position_ids"]),
            Method::new("_compute_is_used", compute::_compute_is_used).depends(&[
                "account_move_line_ids",
                "account_reconcile_model_line_ids",
            ]),
            Method::new("_compute_repartition_lines_str", compute::_compute_repartition_lines_str).depends(&[
                "is_used",
                "repartition_line_ids.account_id",
                "repartition_line_ids.sequence",
                "repartition_line_ids.factor_percent",
                "repartition_line_ids.use_in_tax_closing",
                "repartition_line_ids.tag_ids",
            ]),
            Method::new("_message_log_repartition_lines", compute::_message_log_repartition_lines),
            Method::new("_track_execute", compute::_track_execute),
            Method::new("_compute_invoice_repartition_line_ids", compute::_compute_invoice_repartition_line_ids)
                .depends(&["company_id"]),
            Method::new("_compute_refund_repartition_line_ids", compute::_compute_refund_repartition_line_ids)
                .depends(&["company_id"]),
            Method::new("_compute_has_negative_factor", compute::_compute_has_negative_factor).depends(&[
                "invoice_repartition_line_ids.factor",
                "invoice_repartition_line_ids.repartition_type",
            ]),
            // === Search rewriting (name_search.rs) ===
            Method::new("_parse_name_search", name_search::_parse_name_search),
            Method::new("_search", name_search::_search).model(),
            // === Constraints on the repartition lines (constrains.rs) ===
            Method::new("_check_repartition_lines", constrains::_check_repartition_lines),
            Method::new("_validate_repartition_lines", constrains::_validate_repartition_lines).constrains(&[
                "invoice_repartition_line_ids",
                "refund_repartition_line_ids",
                "repartition_line_ids",
            ]),
            Method::new("_check_children_scope", constrains::_check_children_scope)
                .constrains(&["children_tax_ids", "type_tax_use"]),
            Method::new("_check_company_consistency", constrains::_check_company_consistency).constrains(&["company_id"]),
            // === CRUD (crud.rs) ===
            Method::new("_sanitize_vals", crud::_sanitize_vals),
            Method::new("create", crud::create).create_multi(),
            Method::new("write", crud::write),
            // === Display name and labels (compute.rs) ===
            Method::new("_compute_display_name", compute::_compute_display_name)
                .depends(&["type_tax_use", "tax_scope"])
                .depends_context(&["append_fields", "formatted_display_name"]),
            Method::new("_compute_tax_label", compute::_compute_tax_label).depends(&["name", "invoice_label"]),
            Method::new("_compute_non_deductible_amount", compute::_compute_non_deductible_amount).depends(&[
                "invoice_repartition_line_ids.repartition_type",
                "invoice_repartition_line_ids.use_in_tax_closing",
                "invoice_repartition_line_ids.factor_percent",
            ]),
            Method::new("onchange_amount_type", compute::onchange_amount_type).onchange(&["amount_type"]),
            Method::new("onchange_price_include", compute::onchange_price_include).onchange(&["price_include"]),
            // === TAXES COMPUTATION (tax_computation.rs) ===
            Method::new(
                "_eval_taxes_computation_prepare_product_fields",
                tax_computation::_eval_taxes_computation_prepare_product_fields,
            ),
            Method::new(
                "_eval_taxes_computation_prepare_product_default_values",
                tax_computation::_eval_taxes_computation_prepare_product_default_values,
            )
            .model(),
            Method::new(
                "_eval_taxes_computation_prepare_product_values",
                tax_computation::_eval_taxes_computation_prepare_product_values,
            )
            .model(),
            Method::new(
                "_eval_taxes_computation_turn_to_product_values",
                tax_computation::_eval_taxes_computation_turn_to_product_values,
            ),
            Method::new(
                "_eval_taxes_computation_prepare_product_uom_fields",
                tax_computation::_eval_taxes_computation_prepare_product_uom_fields,
            ),
            Method::new(
                "_eval_taxes_computation_prepare_product_uom_default_values",
                tax_computation::_eval_taxes_computation_prepare_product_uom_default_values,
            )
            .model(),
            Method::new(
                "_eval_taxes_computation_prepare_product_uom_values",
                tax_computation::_eval_taxes_computation_prepare_product_uom_values,
            )
            .model(),
            Method::new(
                "_eval_taxes_computation_turn_to_product_uom_values",
                tax_computation::_eval_taxes_computation_turn_to_product_uom_values,
            ),
            Method::new("_flatten_taxes_and_sort_them", tax_computation::_flatten_taxes_and_sort_them),
            Method::new("_is_price_included", tax_computation::_is_price_included),
            Method::new("_batch_for_taxes_computation", tax_computation::_batch_for_taxes_computation),
            Method::new("_propagate_extra_taxes_base", tax_computation::_propagate_extra_taxes_base),
            Method::new("_eval_tax_amount_fixed_amount", tax_computation::_eval_tax_amount_fixed_amount),
            Method::new("_eval_tax_amount_price_included", tax_computation::_eval_tax_amount_price_included),
            Method::new("_eval_tax_amount_price_excluded", tax_computation::_eval_tax_amount_price_excluded),
            Method::new("_get_tax_details", tax_computation::_get_tax_details),
            Method::new("_adapt_price_unit_to_another_taxes", tax_computation::_adapt_price_unit_to_another_taxes).model(),
            // === GENERIC REPRESENTATION OF BUSINESS OBJECTS (base_line.rs) ===
            Method::new("_export_base_line_extra_tax_data", base_line::_export_base_line_extra_tax_data).model(),
            Method::new("_import_base_line_extra_tax_data", base_line::_import_base_line_extra_tax_data).model(),
            Method::new("_reverse_quantity_base_line_extra_tax_data", base_line::_reverse_quantity_base_line_extra_tax_data)
                .model(),
            Method::new("_turn_base_line_is_refund_flag_off", base_line::_turn_base_line_is_refund_flag_off),
        ]
    }
}

/// `default=lambda self: self.env.company` (account_tax.py:110): the current
/// company of the environment, as the id value the many2one default carries.
fn default_company_id() -> DefaultFn {
    Arc::new(|recs: &Records| {
        Box::pin(async move {
            let company = recs.env().company().await?;
            Ok(super::single_id_value(&company))
        })
    })
}
