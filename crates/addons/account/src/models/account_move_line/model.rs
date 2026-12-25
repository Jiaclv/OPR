//! The `ModelDef` of `AccountMoveLine`
//! (`odoo/addons/account/models/account_move_line.py:22`, `account.move.line`):
//! the meta attributes, every field (Python lines 41-564) and the registration
//! of the methods whose `def` lies in lines 577-1462. The method bodies live
//! in the sibling submodules.

use odoo::prelude::*;

use odoo_orm::fields::{FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::prelude::*;
use odoo_orm::table_objects::TableObject;

use super::{computes, computes_invoice, computes_residual, sql_computes, views, CLASS_INDEXES};

/// `[(value, label), ...]` as the static selection of a field.
fn selection(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(
        pairs
            .iter()
            .map(|(value, label)| (value.to_string(), label.to_string()))
            .collect(),
    )
}

/// `class AccountMoveLine(models.Model)` (account_move_line.py:22): the
/// journal items. `_name = 'account.move.line'`, with
/// `_inherit = ['analytic.mixin', 'mail.track.mixin',
/// 'res.currency.rate.consolidation.mixin', 'product.catalog.line.mixin']`.
pub struct AccountMoveLine;

impl ModelDef for AccountMoveLine {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'account.move.line'`, `_inherit = [...]` — the `_name` is
        // kept (the redefinition case of contract §4).
        let meta = ModelMeta {
            inherit: vec![
                "analytic.mixin".into(),
                "mail.track.mixin".into(),
                "res.currency.rate.consolidation.mixin".into(),
                "product.catalog.line.mixin".into(),
            ],
            ..ModelMeta::new("account.move.line")
                .description("Journal Item")                          // _description
                // `_explanation` (account_move_line.py:27)
                .explanation(
                    "An individual line item within an account.move. Used to detail specific debits, credits, taxes, and products on invoices and journal entries.",
                )
                .order("date desc, move_name desc, id")               // _order
                // `_rec_names_search = ('name', 'move_id', 'product_id')`
                // (account_move_line.py:30)
                .rec_names_search(&["name", "move_id", "product_id"])
                // `_check_company_auto = True` (account_move_line.py:33)
                .check_company_auto(true)
                // `models.Constraint` (account_move_line.py:549-564)
                .sql_constraint(SqlConstraint::new(
                    "_check_credit_debit",
                    "CHECK(display_type IN ('line_section', 'line_subsection', 'line_note') OR credit * debit=0)",
                    "Wrong credit or debit value in accounting entry!",
                ))
                .sql_constraint(SqlConstraint::new(
                    "_check_amount_currency_balance_sign",
                    "CHECK(\n                display_type IN ('line_section', 'line_subsection', 'line_note')\n                OR (\n                    (balance <= 0 AND amount_currency <= 0)\n                    OR\n                    (balance >= 0 AND amount_currency >= 0)\n                )\n            )",
                    "The amount expressed in the secondary currency must be positive when account is debited and negative when account is credited. If the currency is the same as the one from the company, this amount must strictly be equal to the balance.",
                ))
                .sql_constraint(SqlConstraint::new(
                    "_check_accountable_required_fields",
                    "CHECK(display_type IN ('line_section', 'line_subsection', 'line_note') OR account_id IS NOT NULL)",
                    "Missing required account on accountable line.",
                ))
                .sql_constraint(SqlConstraint::new(
                    "_check_non_accountable_fields_null",
                    "CHECK(display_type NOT IN ('line_section', 'line_subsection', 'line_note') OR (amount_currency = 0 AND debit = 0 AND credit = 0 AND account_id IS NULL))",
                    "Forbidden balance or account on non-accountable line",
                ))
        };
        // the class-level `models.Index` attributes (account_move_line.py:569-575),
        // in file order; the name of the SQL object is the class attribute
        // without its leading underscore (`TableObject.__set_name__`)
        CLASS_INDEXES.iter().fold(meta, |meta, (name, definition, unique)| {
            let name = name.trim_start_matches('_');
            debug_assert!(!*unique, "no unique index in the Python class");
            meta.index(TableObject::index(name, *definition))
        })
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // ==============================================================================================
            //                                          JOURNAL ENTRY
            // ==============================================================================================

            // === Parent fields === (account_move_line.py:40)
            FieldDef::many2one("move_id", "account.move")
                .string("Journal Entry")
                .required(true)
                .readonly(true)
                .index(true)
                .bypass_search_access(true)
                .ondelete("cascade")
                .check_company(true),
            FieldDef::many2one("journal_id", "account.journal")
                .related("move_id.journal_id")
                .store(true)
                .precompute(true)
                .index(true)
                .copy(false),
            FieldDef::many2one("journal_group_id", "account.journal.group")
                .string("Ledger")
                .related("journal_id.journal_group_id")
                .store(false),
            FieldDef::many2one("company_id", "res.company")
                .related("move_id.company_id")
                .store(true)
                .readonly(true)
                .precompute(true)
                .index(true),
            FieldDef::many2one("company_currency_id", "res.currency")
                .string("Company Currency")
                .related("move_id.company_currency_id")
                .readonly(true)
                .store(true)
                .precompute(true),
            FieldDef::char("move_name")
                .string("Number")
                .related("move_id.name")
                .store(true)
                .index(IndexSpec::BTree),
            FieldDef::selection("parent_state", selection(&[]))
                .related("move_id.state") // the selection comes from the related field at setup
                .store(true),
            FieldDef::date("date")
                .related("move_id.date")
                .store(true)
                .copy(false)
                .aggregator("min"),
            FieldDef::date("invoice_date")
                .related("move_id.invoice_date")
                .store(true)
                .copy(false)
                .aggregator("min"),
            FieldDef::char("ref")
                .related("move_id.ref")
                .store(true)
                .copy(false)
                .index(IndexSpec::Trigram),
            FieldDef::boolean("is_storno")
                .string("Company Storno Accounting")
                .compute("_compute_is_storno")
                .store(true)
                .readonly(false)
                .precompute(true)
                .copy(false)
                .help("Utility field to express whether the journal item is subject to storno accounting"),
            FieldDef::integer("sequence")
                .compute("_compute_sequence")
                .store(true)
                .readonly(false)
                .precompute(true),
            FieldDef::selection("move_type", selection(&[]))
                .related("move_id.move_type"), // the selection comes from the related field at setup
            FieldDef::many2one("fiscal_position_id", "account.fiscal.position")
                .related("move_id.fiscal_position_id"),

            // === Accountable fields === (account_move_line.py:103)
            FieldDef::many2one("account_id", "account.account")
                .string("Account")
                .compute("_compute_account_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .inverse("_inverse_account_id")
                // `index=False` (account_move_line.py:109): covered by _account_id_date_idx
                .bypass_search_access(true)
                .ondelete("restrict")
                .domain("[('account_type', '!=', 'off_balance')]")
                .check_company(true)
                .tracking(true), // `tracking=True` (account_move_line.py:114)
            // Used for easy configuration of consolidation in the reports
            FieldDef::char("account_name").related("account_id.name"),
            // Used for easy configuration of consolidation in the reports
            FieldDef::char("account_code").related("account_id.code"),
            // TODO: move the search method on the `account_id` field when it's possible to add a
            // search on a stored field (account_move_line.py:118)
            FieldDef::many2one("search_account_id", "account.account")
                .search("_search_account_id")
                .store(false),
            FieldDef::text("name")
                .string("Description")
                .compute("_compute_name")
                .store(true)
                .readonly(false)
                .precompute(true)
                .tracking(true), // `tracking=True` (account_move_line.py:123)
            FieldDef::text("label")
                .string("Label")
                .compute("_compute_label")
                .inverse("_inverse_label"),
            FieldDef::monetary("debit", "company_currency_id")
                .string("Debit")
                .compute("_compute_debit_credit")
                .inverse("_inverse_debit")
                .store(true)
                .precompute(true),
            FieldDef::monetary("credit", "company_currency_id")
                .string("Credit")
                .compute("_compute_debit_credit")
                .inverse("_inverse_credit")
                .store(true)
                .precompute(true),
            FieldDef::monetary("balance", "company_currency_id")
                .string("Balance")
                .compute("_compute_balance")
                .store(true)
                .readonly(false)
                .precompute(true)
                .tracking(true), // `tracking=True` (account_move_line.py:140)
            FieldDef::monetary("consolidation_debit", "consolidation_currency_id")
                .string("Converted debit")
                .compute("_compute_consolidation_rate")
                .compute_sql("_compute_sql_debit_converted") // account_move_line.py:145
                .compute_sudo(true),
            FieldDef::monetary("consolidation_credit", "consolidation_currency_id")
                .string("Converted credit")
                .compute("_compute_consolidation_rate")
                .compute_sql("_compute_sql_credit_converted") // account_move_line.py:152
                .compute_sudo(true),
            FieldDef::monetary("consolidation_balance", "consolidation_currency_id")
                .string("Converted balance")
                .compute("_compute_consolidation_rate")
                .compute_sql("_compute_sql_balance_converted") // account_move_line.py:159
                .compute_sudo(true),
            FieldDef::monetary("cumulated_balance", "company_currency_id")
                .string("Cumulated Balance")
                .compute("_compute_cumulated_balance")
                .exportable(false)
                .help("Cumulated balance for the account."),
            FieldDef::float("currency_rate")
                .compute("_compute_currency_rate")
                .help("Currency rate from company currency to document currency."),
            FieldDef::monetary("amount_currency", "currency_id")
                .string("Amount in Currency")
                .compute("_compute_amount_currency")
                .inverse("_inverse_amount_currency")
                .store(true)
                .readonly(false)
                .precompute(true)
                .help("The amount expressed in an optional other currency if it is a multi-currency entry."),
            FieldDef::many2one("currency_id", "res.currency")
                .string("Currency")
                .compute("_compute_currency_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .required(true),
            FieldDef::boolean("is_same_currency").compute("_compute_same_currency"),
            FieldDef::many2one("partner_id", "res.partner")
                .string("Partner")
                .compute("_compute_partner_id")
                .inverse("_inverse_partner_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .ondelete("restrict"),
            // Technical field indicating if the line was captured automatically by import/ocr etc
            FieldDef::boolean("is_imported"),

            // === Origin fields === (account_move_line.py:192)
            FieldDef::many2one("reconcile_model_id", "account.reconcile.model")
                .string("Reconciliation Model")
                .copy(false)
                .readonly(true)
                .check_company(true),
            FieldDef::many2one("payment_id", "account.payment")
                .string("Originator Payment")
                .related("move_id.origin_payment_id")
                .store(true)
                .bypass_search_access(true)
                .index(IndexSpec::BTreeNotNull)
                .help("The payment that created this entry"),
            FieldDef::many2one("statement_line_id", "account.bank.statement.line")
                .string("Originator Bank Transaction")
                .related("move_id.statement_line_id")
                .store(true)
                .bypass_search_access(true)
                .index(IndexSpec::BTreeNotNull)
                .help("The bank transaction that created this entry"),
            FieldDef::many2one("statement_id", "account.bank.statement")
                .related("statement_line_id.statement_id")
                .store(true)
                .bypass_search_access(true)
                .index(IndexSpec::BTreeNotNull)
                .copy(false)
                .help("The bank statement used for bank reconciliation"),
            FieldDef::many2one("commercial_partner_country", "res.country")
                .string("Commercial Partner Country")
                .related("move_id.commercial_partner_id.country_id"),

            // === Tax fields === (account_move_line.py:225)
            FieldDef::many2many(
                "tax_ids",
                "account.tax",
                "account_move_line_account_tax_rel",
                "account_move_line_id",
                "account_tax_id",
            )
            .string("Taxes")
            .compute("_compute_tax_ids")
            .store(true)
            .readonly(false)
            .precompute(true)
            .context(vals! {"active_test": false, "hide_original_tax_ids": true})
            .check_company(true)
            .tracking(true), // `tracking=True` (account_move_line.py:235)
            FieldDef::many2one("group_tax_id", "account.tax")
                .string("Originator Group of Taxes")
                .index(IndexSpec::BTreeNotNull)
                .check_company(true),
            FieldDef::many2one("tax_line_id", "account.tax")
                .string("Originator Tax")
                .related("tax_repartition_line_id.tax_id")
                .store(true)
                .precompute(true)
                .ondelete("restrict")
                .index(IndexSpec::BTreeNotNull)
                .help("Indicates that this journal item is a tax line"),
            // used in the widget tax-group-custom-field
            FieldDef::many2one("tax_group_id", "account.tax")
                .string("Originator tax group")
                .related("tax_line_id.tax_group_id")
                .store(true)
                .precompute(true),
            FieldDef::monetary("tax_base_amount", "company_currency_id")
                .string("Base Amount")
                .readonly(true),
            FieldDef::many2one("tax_repartition_line_id", "account.tax.repartition.line")
                .string("Originator Tax Distribution Line")
                .ondelete("restrict")
                .index(IndexSpec::BTreeNotNull)
                .readonly(true)
                .check_company(true)
                .help("Tax distribution line that caused the creation of this move line, if any"),
            FieldDef::many2many(
                "tax_tag_ids",
                "account.account.tag",
                // Python leaves the relation implicit: the field is not stored
                // (`fields_relational.py:1343` clears it) and the setup would
                // refuse the canonical name of a self-referential field.
                "account_move_line_account_account_tag_rel",
                "account_move_line_id",
                "account_account_tag_id",
            )
            .string("Tags")
            .ondelete("restrict")
            .context(vals! {"active_test": false})
            .tracking(true) // `tracking=True` (account_move_line.py:272)
            .help("Tags assigned to this line by the tax creating it, if any. It determines its impact on financial reports."),
            // Technical field holding custom data for the taxes computation engine.
            FieldDef::json("extra_tax_data"),
            FieldDef::selection("document_tax_mode", selection(&[]))
                .related("move_id.document_tax_mode"), // the selection comes from the related field at setup

            // === Reconciliation fields === (account_move_line.py:279)
            FieldDef::monetary("amount_residual", "company_currency_id")
                .string("Residual Amount")
                .compute("_compute_amount_residual")
                .store(true)
                .help("The residual amount on a journal item expressed in the company currency."),
            FieldDef::monetary("amount_residual_currency", "currency_id")
                .string("Residual Amount in Currency")
                .compute("_compute_amount_residual")
                .store(true)
                .help("The residual amount on a journal item expressed in its currency (possibly not the company currency)."),
            FieldDef::boolean("reconciled").compute("_compute_amount_residual").store(true),
            FieldDef::many2one("full_reconcile_id", "account.full.reconcile")
                .string("Matching")
                .copy(false)
                .index(IndexSpec::BTreeNotNull)
                .readonly(true),
            FieldDef::one2many("matched_debit_ids", "account.partial.reconcile", "credit_move_id")
                .string("Matched Debits")
                .readonly(true)
                .help("Debit journal items that are matched with this journal item."),
            FieldDef::one2many("matched_credit_ids", "account.partial.reconcile", "debit_move_id")
                .string("Matched Credits")
                .readonly(true)
                .help("Credit journal items that are matched with this journal item."),
            FieldDef::many2many(
                "reconciled_lines_ids",
                "account.move.line",
                // Python leaves the relation implicit: the field is not stored
                // (`fields_relational.py:1343` clears it) and the setup would
                // refuse the canonical name of a self-referential field.
                "account_move_line_account_move_line_rel",
                "account_move_line_id",
                "reconciled_line_id",
            )
            .compute("_compute_reconciled_lines_ids")
            .inverse("_inverse_reconciled_lines_ids"),
            // Technical field that filters the reconciled_lines_ids to remove the exchange diff line.
            FieldDef::many2many(
                "reconciled_lines_excluding_exchange_diff_ids",
                "account.move.line",
                // Not stored, like `reconciled_lines_ids` above.
                "account_move_line_account_move_line_excl_rel",
                "account_move_line_id",
                "reconciled_line_excl_id",
            )
            .compute("_compute_reconciled_lines_excluding_exchange_diff_ids"),
            // Used to set the recon_limit in the context to enable the residual_at_date computations.
            FieldDef::date("open_on")
                .string("Unreconciled On")
                .store(false)
                .search("_search_open_on_date")
                .help("Limit the date for the Residual (at date) fields."),
            FieldDef::monetary("residual_at_date", "company_currency_id")
                .string("Residual (at date)")
                .compute("_compute_residual_at_date")
                .compute_sql("_compute_sql_residual_at_date") // account_move_line.py:331
                .compute_sudo(true)
                .help("The residual amount (at date) on a journal item expressed in the company currency."),
            FieldDef::monetary("residual_currency_at_date", "currency_id")
                .string("Residual in currency (at date)")
                .compute("_compute_residual_at_date")
                .compute_sql("_compute_sql_residual_currency_at_date") // account_move_line.py:338
                .compute_sudo(true)
                .help("The residual amount (at date) on a journal item expressed in its currency."),

            // Those fields are here only to be used in the Bankrec widget JS for performance purpose
            FieldDef::many2one("first_reconciled_lines_id", "account.move.line")
                .compute("_compute_reconciled_lines_ids"),
            FieldDef::integer("count_reconciled_lines").compute("_compute_reconciled_lines_ids"),
            FieldDef::many2one(
                "first_reconciled_lines_excluding_exchange_diff_id",
                "account.move.line",
            )
            .compute("_compute_reconciled_lines_excluding_exchange_diff_ids"),
            FieldDef::integer("count_reconciled_lines_excluding_exchange_diff")
                .compute("_compute_reconciled_lines_excluding_exchange_diff_ids"),
            FieldDef::many2many(
                "exchange_move_ids",
                "account.move",
                // Not stored (compute only), like `reconciled_lines_ids` above.
                "account_move_line_account_move_rel",
                "account_move_line_id",
                "exchange_move_id",
            )
            .compute("_compute_exchange_move"),
            FieldDef::char("matching_number")
                .string("Matching #")
                .copy(false)
                .index(IndexSpec::BTree)
                .help("Matching number for this line, 'P' if it is only partially reconcile, or the name of the full reconcile if it exists."),
                // can also start with `I` for imports: see `_reconcile_marked`
            FieldDef::boolean("is_account_reconcile").related("account_id.reconcile"),

            // === Related fields === (account_move_line.py:369)
            FieldDef::selection("account_type", selection(&[]))
                .related("account_id.account_type") // the selection comes from the related field at setup
                .string("Internal Type"),
            FieldDef::selection("account_internal_group", selection(&[]))
                .related("account_id.internal_group"), // the selection comes from the related field at setup
            FieldDef::many2one("account_root_id", "account.root")
                .related("account_id.root_id")
                .string("Account Root")
                .depends_context(&["company"]),
            FieldDef::many2one("product_category_id", "product.category")
                .related("product_id.product_tmpl_id.categ_id"),

            // ==============================================================================================
            //                                          INVOICE
            // ==============================================================================================

            FieldDef::selection(
                "display_type",
                selection(&[
                    ("product", "Product"),
                    ("cogs", "Cost of Goods Sold"),
                    ("tax", "Tax"),
                    ("discount", "Discount"),
                    ("rounding", "Rounding"),
                    ("payment_term", "Payment Term"),
                    ("line_section", "Section"),
                    ("line_subsection", "Subsection"),
                    ("line_note", "Note"),
                    ("epd", "Early Payment Discount"),
                    ("non_deductible_product_total", "Non Deductible Products Total"),
                    ("non_deductible_product", "Non Deductible Products"),
                    ("non_deductible_tax", "Non Deductible Tax"),
                ]),
            )
            .compute("_compute_display_type")
            .store(true)
            .readonly(false)
            .precompute(true)
            .required(true),
            // section related fields
            FieldDef::boolean("collapse_composition")
                .string("Hide Composition")
                .help("If checked, the lines below this section will not be displayed in reports and portal."),
            FieldDef::boolean("collapse_prices")
                .string("Hide Prices")
                .help("If checked, the prices of the lines below this section will not be displayed in reports and portal."),
            FieldDef::many2one("parent_id", "account.move.line")
                .string("Parent Section Line")
                .compute("_compute_parent_id")
                .compute_sudo(true),
            FieldDef::many2one("product_id", "product.product")
                .string("Product")
                .inverse("_inverse_product_id")
                .ondelete("restrict")
                .check_company(true)
                .index(true),
            FieldDef::many2many(
                "allowed_uom_ids",
                "uom.uom",
                // Not stored (compute only), like `reconciled_lines_ids` above.
                "account_move_line_uom_rel",
                "account_move_line_id",
                "uom_id",
            )
            .compute("_compute_allowed_uom_ids"),
            FieldDef::many2one("product_uom_id", "uom.uom")
                .string("Unit")
                .domain("[('id', 'in', allowed_uom_ids)] if allowed_uom_ids else []")
                .compute("_compute_product_uom_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .ondelete("restrict"),
            FieldDef::float("quantity")
                .string("Quantity")
                .compute("_compute_quantity")
                .store(true)
                .readonly(false)
                .precompute(true)
                .digits("Product Unit")
                .help("The optional quantity expressed by this line, eg: number of product sold. The quantity is not a legal requirement but is very useful for some reports."),
            // technical field used to keep track in the originating line of the anglo-saxon lines
            FieldDef::many2one("cogs_origin_id", "account.move.line")
                .copy(false)
                .index(IndexSpec::BTreeNotNull),
            FieldDef::date("date_maturity")
                .string("Due Date")
                .index(true)
                .tracking(true) // `tracking=True` (account_move_line.py:451)
                .help("This field is used for payable and receivable journal entries. You can put the limit date for the payment of this line."),

            // === Price fields === (account_move_line.py:456)
            FieldDef::float("price_unit")
                .string("Unit Price")
                .compute("_compute_price_unit")
                .store(true)
                .readonly(false)
                .precompute(true)
                .min_display_digits("Product Price"),
            FieldDef::monetary("price_subtotal", "currency_id")
                .string("Subtotal")
                .compute("_compute_totals")
                .store(true),
            FieldDef::monetary("price_total", "currency_id")
                .string("Total")
                .compute("_compute_totals")
                .store(true),
            FieldDef::float("discount")
                .string("Discount (%)")
                .min_display_digits("Discount")
                .default(v!(0.0)),
            FieldDef::selection("tax_calculation_rounding_method", selection(&[]))
                .related("company_id.tax_calculation_rounding_method") // the selection comes from the related field at setup
                .string("Tax calculation rounding method")
                .readonly(true),
            FieldDef::float("deductible_percentage")
                .string("Professional Expense Deductibility Percentage")
                .default(v!(1.0))
                .help("The share of this expense used for business purposes. VAT is only deductible on this portion; the rest is treated as a private expense. Use this for mixed-use costs (e.g. a home office, a car used partly for personal trips)."),

            // === Invoice sync fields === (account_move_line.py:488)
            FieldDef::json("term_key").compute("_compute_term_key").exportable(false),
            FieldDef::json("epd_key").compute("_compute_epd_key").exportable(false),
            FieldDef::json("epd_needed").compute("_compute_epd_needed").exportable(false),
            FieldDef::boolean("epd_dirty").compute("_compute_epd_needed"),
            FieldDef::json("discount_allocation_key")
                .compute("_compute_discount_allocation_key")
                .exportable(false),
            FieldDef::json("discount_allocation_needed")
                .compute("_compute_discount_allocation_needed")
                .exportable(false),
            FieldDef::boolean("discount_allocation_dirty").compute("_compute_discount_allocation_needed"),

            // === Analytic fields === (account_move_line.py:497)
            FieldDef::one2many("analytic_line_ids", "account.analytic.line", "move_line_id")
                .string("Analytic lines"),
            // add the inverse function used to trigger the creation/update of the analytic lines
            // accordingly (field originally defined in the analytic mixin)
            FieldDef::json("analytic_distribution").inverse("_inverse_analytic_distribution"),
            FieldDef::boolean("has_invalid_analytics").compute("_compute_has_invalid_analytics"),

            // === Early Pay fields === (account_move_line.py:507)
            FieldDef::date("discount_date")
                .string("Discount Date")
                .store(true)
                .readonly(true)
                .help("Last date at which the discounted amount must be paid in order for the Early Payment Discount to be granted"),
            // Discounted amount to pay when the early payment discount is applied
            FieldDef::monetary("discount_amount_currency", "currency_id")
                .string("Discount amount in Currency")
                .store(true),
            // Discounted balance when the early payment discount is applied
            FieldDef::monetary("discount_balance", "company_currency_id")
                .string("Discount Balance")
                .store(true),

            // === Payment Fields === (account_move_line.py:527)
            // payment_date is the closest date to the date the aml was created between discount_date
            // and date_maturity.
            FieldDef::date("payment_date")
                .string("Next Payment Date")
                .compute("_compute_payment_date")
                .compute_sql("_compute_sql_payment_date") // account_move_line.py:532 (the method: unit account_move_line_2)
                .compute_sudo(true)
                .search("_search_payment_date"),

            // === Misc Information === (account_move_line.py:537)
            FieldDef::boolean("is_refund").compute("_compute_is_refund"),
            FieldDef::boolean("no_followup")
                .string("No Reminder")
                .compute("_compute_no_followup")
                .inverse("_inverse_no_followup")
                .store(true)
                .readonly(false)
                .help("Exclude this journal item from Reminder reports."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // == Views / read group overrides == (account_move_line.py:577-616)
            Method::new("get_views", views::get_views).model(),
            Method::new("_get_view", views::_get_view).model(),
            Method::new("formatted_read_group", views::formatted_read_group).model(),
            // == Journal-entry computes == (account_move_line.py:622-893)
            Method::new("_compute_display_type", computes::_compute_display_type)
                .depends(&["move_id"]),
            Method::new("_compute_partner_id", computes::_compute_partner_id),
            Method::new("_compute_currency_id", computes::_compute_currency_id)
                .depends(&["move_id.currency_id"]),
            Method::new("_compute_name", computes::_compute_name)
                .depends(&["product_id", "move_id.ref", "move_id.payment_reference"]),
            Method::new("_compute_label", computes::_compute_label)
                .depends_context(&["display_default_code"])
                .depends(&["product_id", "name"]),
            Method::new("_inverse_label", computes::_inverse_label),
            Method::new("_compute_account_id", computes::_compute_account_id),
            Method::new("_search_account_id", computes::_search_account_id).model(),
            Method::new("_compute_is_storno", computes::_compute_is_storno).depends(&[
                "move_id.is_storno",
                "display_type",
                "price_unit",
                "quantity",
            ]),
            Method::new("_compute_balance", computes::_compute_balance).depends(&["move_id"]),
            Method::new("_compute_debit_credit", computes::_compute_debit_credit)
                .depends(&["balance"]),
            Method::new("_compute_currency_rate", computes::_compute_currency_rate).depends(&[
                "currency_id",
                "company_id",
                "move_id.invoice_currency_rate",
                "move_id.date",
            ]),
            Method::new("_compute_same_currency", computes::_compute_same_currency)
                .depends(&["currency_id", "company_currency_id"]),
            Method::new("_compute_amount_currency", computes::_compute_amount_currency)
                .depends(&["currency_rate", "balance"]),
            // == Consolidation / cumulated balance / residual computes ==
            // (account_move_line.py:955-1219)
            Method::new(
                "_compute_consolidation_rate",
                computes_residual::_compute_consolidation_rate,
            )
            .depends_context(&[
                "allowed_company_ids",
                "currency_translation",
                "date_from",
                "date_to",
                "cta_date_to",
            ]),
            Method::new(
                "_compute_cumulated_balance",
                computes_residual::_compute_cumulated_balance,
            )
            .depends_context(&["order_cumulated_balance", "domain_cumulated_balance"]),
            Method::new("_search_open_on_date", computes_residual::_search_open_on_date),
            Method::new(
                "_compute_residual_at_date",
                computes_residual::_compute_residual_at_date,
            )
            .depends_context(&["recon_limit"]),
            Method::new(
                "_compute_amount_residual",
                computes_residual::_compute_amount_residual,
            )
            .depends(&[
                "debit",
                "credit",
                "amount_currency",
                "account_id",
                "currency_id",
                "company_id",
                "matched_debit_ids",
                "matched_credit_ids",
            ]),
            // == Invoice computes == (account_move_line.py:1223-1462)
            Method::new(
                "_compute_allowed_uom_ids",
                computes_invoice::_compute_allowed_uom_ids,
            )
            .depends(&["product_id", "product_id.uom_id", "product_id.uom_ids", "product_id.extra_uom_ids"]),
            Method::new(
                "_compute_product_uom_id",
                computes_invoice::_compute_product_uom_id,
            )
            .depends(&["product_id"]),
            Method::new("_compute_quantity", computes_invoice::_compute_quantity)
                .depends(&["display_type"]),
            Method::new("_compute_sequence", computes_invoice::_compute_sequence)
                .depends(&["display_type"]),
            Method::new("_compute_totals", computes_invoice::_compute_totals).depends(&[
                "quantity",
                "discount",
                "price_unit",
                "tax_ids",
                "currency_id",
                "document_tax_mode",
                "extra_tax_data",
            ]),
            Method::new("_compute_price_unit", computes_invoice::_compute_price_unit)
                .depends(&["product_id", "product_uom_id"]),
            Method::new("_compute_tax_ids", computes_invoice::_compute_tax_ids)
                .depends(&["product_id"]),
            Method::new("_get_computed_taxes", computes_invoice::_get_computed_taxes),
            Method::new(
                "_get_default_taxes_on_vat_disabled",
                computes_invoice::_get_default_taxes_on_vat_disabled,
            ),
            Method::new(
                "_compute_discount_allocation_key",
                computes_invoice::_compute_discount_allocation_key,
            )
            .depends(&["account_id", "company_id"]),
            Method::new(
                "_compute_discount_allocation_needed",
                computes_invoice::_compute_discount_allocation_needed,
            )
            .depends(&[
                "account_id",
                "company_id",
                "currency_rate",
                "move_id.line_ids.account_id",
                "move_id.line_ids.discount",
                "move_id.line_ids.quantity",
                "move_id.line_ids.price_unit",
                "move_id.line_ids.tax_ids",
                "move_id.line_ids.analytic_distribution",
            ]),
            Method::new("_compute_epd_key", computes_invoice::_compute_epd_key).depends(&[
                "tax_ids",
                "account_id",
                "company_id",
            ]),
            // == SQL computes == (account_move_line.py:899-952, 1091-1142)
            Method::new(
                "_compute_sql_consolidation_rate",
                sql_computes::_compute_sql_consolidation_rate,
            ),
            Method::new(
                "_compute_sql_debit_converted",
                sql_computes::_compute_sql_debit_converted,
            ),
            Method::new(
                "_compute_sql_credit_converted",
                sql_computes::_compute_sql_credit_converted,
            ),
            Method::new(
                "_compute_sql_balance_converted",
                sql_computes::_compute_sql_balance_converted,
            ),
            Method::new(
                "_compute_sql_residual_at_date",
                sql_computes::_compute_sql_residual_at_date,
            )
            .depends_context(&["recon_limit"]),
            Method::new(
                "_compute_sql_residual_currency_at_date",
                sql_computes::_compute_sql_residual_currency_at_date,
            )
            .depends_context(&["recon_limit"]),
        ]
    }
}
