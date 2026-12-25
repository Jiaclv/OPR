//! Port of `odoo/addons/account/models/company.py` lines 73-1541
//! (unit account-mdl-company_2).
//!
//! The range is the body of the `ResCompany` class (`_name = _inherit =
//! ['res.company', 'mail.thread']`): the accounting fields of `res.company`
//! and the methods whose `def` lies in those lines (the lock-date machinery,
//! the batch-payment sequence, the opening move, the hash-integrity report
//! and the stock-closing helpers). It is ported as a pure extension of
//! `res.company` — the defining class lives in the base addon (unit
//! base-res-company) and the tail of the class (lines 1543-1646) belongs to
//! unit account-mdl-company_3. The module constants of the file (lines 1-70)
//! are ported by unit account-mdl-company; the ones this range uses are
//! transcribed below (see the status file, "For the integrator").
//!
//! Submodules, by theme (the Python order is kept inside each of them):
//! - [`util`]: the shared dynamic-call and formatting helpers;
//! - [`computes`]: the compute / inverse methods, lines 433-607 and 1282-1290;
//! - [`checks`]: the `@api.constrains` methods, lines 411-462;
//! - [`lock_dates`]: the lock-date machinery, lines 671-894;
//! - [`batch_payment`]: the batch-payment sequence and onboardings, 394-408 and 613-639;
//! - [`crud`]: `create` and `write`, lines 642-654 and 896-930;
//! - [`accounts`]: the chart-of-accounts / opening-move helpers, 656-669 and 987-1155;
//! - [`actions`]: the setting and onboarding actions, 933-960 and 1110-1119;
//! - [`hash_integrity`]: the hash-integrity report, fiscal years and record
//!   locking, lines 1158-1279;
//! - [`stock`]: the stock-valuation closing, lines 1292-1541.

#[path = "company_2/util.rs"]
pub mod util;
#[path = "company_2/computes.rs"]
pub mod computes;
#[path = "company_2/checks.rs"]
pub mod checks;
#[path = "company_2/lock_dates.rs"]
pub mod lock_dates;
#[path = "company_2/batch_payment.rs"]
pub mod batch_payment;
#[path = "company_2/crud.rs"]
pub mod crud;
#[path = "company_2/accounts.rs"]
pub mod accounts;
#[path = "company_2/actions.rs"]
pub mod actions;
#[path = "company_2/hash_integrity.rs"]
pub mod hash_integrity;
#[path = "company_2/stock.rs"]
pub mod stock;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// Module constants of company.py the range uses (lines 1-70): the canonical
// definitions live in [`crate::models::company`] (the unit owning those
// lines); this file re-exports them for its submodules and tests.
// ---------------------------------------------------------------------------

pub use crate::models::company::{
    INTEGRITY_HASH_BATCH_SIZE, LOCK_DATE_FIELDS, MONTH_SELECTION, SOFT_LOCK_DATE_FIELDS,
    STORNO_MANDATORY_COUNTRIES, STORNO_OPTIONAL_COUNTRIES,
};

/// `MAX_HASH_VERSION` (`account/models/account_move.py:49`, imported at
/// company.py:13) — the canonical constant of `crate::models::account_move`.
pub use crate::models::account_move::MAX_HASH_VERSION;

/// `ACCOUNT_DOMAIN` (`account/models/product.py:10`, imported at company.py:14)
/// — the canonical constant of `crate::models::product`.
pub use crate::models::product::ACCOUNT_DOMAIN;

// ---------------------------------------------------------------------------
// `company_default_for` (base/models/res_company.py:19-57): the attributes of
// a company-dependent field syncing with `ir.default`. The port's `FieldDef`
// cannot carry custom parameters, so the data travels beside the field and
// the three closures wire the (still `todo!()`) sync functions in.
// ---------------------------------------------------------------------------

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The `(fname, target_model, target_fname)` of the `company_default_for`
/// fields of this class, in field order.
pub static COMPANY_DEFAULT_FOR: &[(&str, &str, &str)] = &[
    ("account_credit_limit", "res.partner", "credit_limit"),
    ("income_account_id", "product.category", "property_account_income_categ_id"),
    ("expense_account_id", "product.category", "property_account_expense_categ_id"),
    ("receivable_account_id", "res.partner", "property_account_receivable_id"),
    ("payable_account_id", "res.partner", "property_account_payable_id"),
    ("account_stock_valuation_id", "product.category", "property_stock_valuation_account_id"),
    ("inventory_valuation", "product.category", "property_valuation"),
    ("account_stock_journal_id", "product.category", "property_stock_journal"),
    ("cost_method", "product.category", "property_cost_method"),
    ("cash_rounding_profit_account_id", "account.cash.rounding", "profit_account_id"),
    ("cash_rounding_loss_account_id", "account.cash.rounding", "loss_account_id"),
];

// ---------------------------------------------------------------------------
// `ResCompany` (company.py:73).
// ---------------------------------------------------------------------------

/// The methods and accounting fields of `res.company` whose `def` lies in
/// lines 73-1541 of `account/models/company.py`, registered as a pure
/// extension of `res.company` (the Python class carries
/// `_name = _inherit = ['res.company', 'mail.thread']`; the mail.thread
/// inheritance is folded by the integrator — see the status file).
pub struct ResCompany;

impl ModelDef for ResCompany {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["res.company"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::integer("fiscalyear_last_day").default(v!(31)).required(true),
            FieldDef::selection("fiscalyear_last_month", selection(MONTH_SELECTION))
                .default(v!("12"))
                .required(true),
            FieldDef::date("fiscalyear_lock_date")
                .string("Global Lock Date")
                .tracking(true)
                .help("Any entry up to and including that date will be postponed to a later time, in accordance with its journal's sequence."),
            FieldDef::date("tax_lock_date")
                .string("Tax Return Lock Date")
                .tracking(true)
                .help("Any entry with taxes up to and including that date will be postponed to a later time, in accordance with its journal's sequence. The tax lock date is automatically set when the tax closing entry is posted."),
            FieldDef::date("sale_lock_date")
                .string("Sales Lock Date")
                .tracking(true)
                .help("Any sales entry prior to and including this date will be postponed to a later date, in accordance with its journal's sequence."),
            FieldDef::date("purchase_lock_date")
                .string("Purchase Lock date")
                .tracking(true)
                .help("Any purchase entry prior to and including this date will be postponed to a later date, in accordance with its journal's sequence."),
            FieldDef::date("hard_lock_date")
                .string("Hard Lock Date")
                .tracking(true)
                .help("Any entry up to and including that date will be postponed to a later time, in accordance with its journal sequence. This lock date is irreversible and does not allow any exception."),
            // The user lock date fields are explicitly invalidated when
            //   * writing the corresponding lock date field on any company
            //   * an exception for that field is created (for any company)
            //   * an exception for that field is revoked (for any company)
            // A `@api.depends` is necessary for the `@api.depends_context` to work correctly
            FieldDef::date("user_fiscalyear_lock_date").compute("_compute_user_fiscalyear_lock_date"),
            FieldDef::date("user_tax_lock_date").compute("_compute_user_tax_lock_date"),
            FieldDef::date("user_sale_lock_date").compute("_compute_user_sale_lock_date"),
            FieldDef::date("user_purchase_lock_date").compute("_compute_user_purchase_lock_date"),
            FieldDef::date("user_hard_lock_date").compute("_compute_user_hard_lock_date"),
            FieldDef::many2one("transfer_account_id", "account.account")
                .check_company(true)
                .domain(DomainSpec::from(
                    "[('reconcile', '=', True), ('account_type', '=', 'asset_current')]",
                ))
                .string("Inter-Banks Transfer Account")
                .help("Intermediary account used when moving money from a liquidity account to another"),
            FieldDef::boolean("expects_chart_of_accounts")
                .string("Expects a Chart of Accounts")
                .default(v!(true)),
            FieldDef::selection("chart_template", SelectionSpec::Method("_chart_template_selection")),
            FieldDef::char("bank_account_code_prefix").string("Prefix of the bank accounts"),
            FieldDef::char("cash_account_code_prefix").string("Prefix of the cash accounts"),
            FieldDef::many2one("default_cash_difference_income_account_id", "account.account")
                .string("Cash Difference Income")
                .check_company(true),
            FieldDef::many2one("default_cash_difference_expense_account_id", "account.account")
                .string("Cash Difference Expense")
                .check_company(true),
            FieldDef::many2one("account_journal_suspense_account_id", "account.account")
                .string("Journal Suspense Account")
                .check_company(true),
            FieldDef::many2one("account_journal_early_pay_discount_gain_account_id", "account.account")
                .string("Cash Discount Write-Off Gain Account")
                .check_company(true),
            FieldDef::many2one("account_journal_early_pay_discount_loss_account_id", "account.account")
                .string("Cash Discount Write-Off Loss Account")
                .check_company(true),
            FieldDef::char("transfer_account_code_prefix").string("Prefix of the transfer accounts"),
            FieldDef::many2one("account_sale_tax_id", "account.tax")
                .string("Default Sale Tax")
                .check_company(true),
            FieldDef::many2one("account_purchase_tax_id", "account.tax")
                .string("Default Purchase Tax")
                .check_company(true),
            FieldDef::many2one("account_purchase_receipt_fiscal_position_id", "account.fiscal.position")
                .string("Default Purchase Receipt Fiscal Position")
                .check_company(true),
            FieldDef::selection(
                "tax_calculation_rounding_method",
                selection(&[("round_globally", "Round per Tax"), ("round_per_line", "Round per Line")]),
            )
            .default(v!("round_globally"))
            .string("Tax Calculation Rounding Method"),
            FieldDef::many2one("currency_exchange_journal_id", "account.journal")
                .string("Exchange Gain or Loss Journal")
                .domain(DomainSpec::Static(v!([v!(["type", "=", "general"])]))),
            FieldDef::many2one("income_currency_exchange_account_id", "account.account")
                .string("Gain Exchange Rate Account")
                .check_company(true)
                .domain(DomainSpec::from("[('internal_group', '=', 'income')]")),
            FieldDef::many2one("expense_currency_exchange_account_id", "account.account")
                .string("Loss Exchange Rate Account")
                .check_company(true)
                .domain(DomainSpec::from("[('account_type', 'in', ('expense', 'expense_other'))]")),
            FieldDef::boolean("anglo_saxon_accounting").string("Use anglo-saxon accounting"),
            FieldDef::one2many("bank_journal_ids", "account.journal", "company_id")
                .domain(DomainSpec::Static(v!([v!(["type", "=", "bank"])])))
                .string("Bank Journals"),
            FieldDef::many2one("incoterm_id", "account.incoterms")
                .string("Default incoterm")
                .help("International Commercial Terms are a series of predefined commercial terms used in international transactions."),
            FieldDef::boolean("qr_code")
                .string("Display QR-code on invoices")
                .compute("_compute_qr_code")
                .store(true)
                .readonly(false),
            FieldDef::boolean("link_qr_code").string("Display Link QR-code"),
            FieldDef::boolean("display_invoice_amount_total_words").string("Total amount of invoice in words"),
            FieldDef::boolean("display_invoice_tax_company_currency")
                .string("Taxes in company currency")
                .default(v!(true)),
            FieldDef::boolean("account_use_credit_limit")
                .string("Sales Credit Limit")
                .help("Enable the use of credit limit on partners."),
            company_default_for(
                FieldDef::float("account_credit_limit").string("Default Credit Limit"),
                "account_credit_limit",
                "res.partner",
                "credit_limit",
            ),
            FieldDef::many2one("batch_payment_sequence_id", "ir.sequence").readonly(true).copy(false),
            FieldDef::boolean("vat_check_vies").string("Verify VAT Numbers with VIES"),
            // Fields of the setup step for opening move
            FieldDef::many2one("account_opening_move_id", "account.move")
                .string("Opening Journal Entry")
                .help("The journal entry containing the initial balance of all this company's accounts."),
            FieldDef::many2one("account_opening_journal_id", "account.journal")
                .string("Opening Journal")
                .related("account_opening_move_id.journal_id")
                .help("Journal where the opening entry of this company's accounting has been posted.")
                .readonly(false),
            FieldDef::date("account_opening_date")
                .string("Opening Entry")
                .help("That is the date of the opening entry.")
                .default(account_opening_date_default()),
            FieldDef::html("invoice_terms").string("Default Terms and Conditions").translate(true),
            FieldDef::selection(
                "terms_type",
                selection(&[("plain", "Add a Note"), ("html", "Add a link to a Web Page")]),
            )
            .string("Terms & Conditions format")
            .default(v!("plain")),
            FieldDef::html("invoice_terms_html")
                .string("Default Terms and Conditions as a Web page")
                .translate(true)
                .html_option("sanitize_attributes", false)
                .html_option("sanitize_form", false)
                .compute("_compute_invoice_terms_html")
                .store(true)
                .readonly(false),
            // Needed in the Point of Sale
            FieldDef::many2one("account_default_pos_receivable_account_id", "account.account")
                .string("Default PoS Receivable Account")
                .check_company(true),
            // Accrual Accounting
            FieldDef::many2one("expense_accrual_account_id", "account.account")
                .help("Account used to move the period of an expense")
                .check_company(true)
                .domain(DomainSpec::from(
                    "[('internal_group', '=', 'liability'), ('account_type', 'not in', ('asset_receivable', 'liability_payable'))]",
                )),
            FieldDef::many2one("revenue_accrual_account_id", "account.account")
                .help("Account used to move the period of a revenue")
                .check_company(true)
                .domain(DomainSpec::from(
                    "[('internal_group', '=', 'asset'), ('account_type', 'not in', ('asset_receivable', 'liability_payable'))]",
                )),
            FieldDef::many2one("automatic_entry_default_journal_id", "account.journal")
                .domain(DomainSpec::from("[('type', '=', 'general')]"))
                .check_company(true)
                .help("Journal used by default for moving the period of an entry"),
            // Taxes
            FieldDef::many2one("domestic_fiscal_position_id", "account.fiscal.position")
                .compute("_compute_domestic_fiscal_position_id")
                .store(true),
            FieldDef::many2one("account_fiscal_country_id", "res.country")
                .string("Fiscal Country")
                .compute("_compute_account_tax_fiscal_country")
                .store(true)
                .readonly(false)
                .recursive(true)
                .help("The country to use the tax reports from for this company"),
            FieldDef::json("account_fiscal_country_group_codes")
                .compute("_compute_account_fiscal_country_group_codes"),
            FieldDef::many2many("account_enabled_tax_country_ids", "res.country", "", "", "")
                .string("l10n-used countries")
                .compute("_compute_account_enabled_tax_country_ids")
                .help("Technical field containing the countries for which this company is using tax-related features(hence the ones for which l10n modules need to show tax-related fields)."),
            FieldDef::boolean("vat_disabled")
                .string("Not Subject to VAT")
                .compute("_compute_vat_disabled")
                .inverse("_inverse_vat_disabled")
                .store(true),
            FieldDef::boolean("vat_disabled_available")
                .string("'Not Subject to VAT' Available")
                .compute("_compute_vat_disabled_available"),
            // Cash basis taxes
            FieldDef::boolean("tax_exigibility").string("Use Cash Basis"),
            FieldDef::many2one("tax_cash_basis_journal_id", "account.journal")
                .check_company(true)
                .string("Cash Basis Journal"),
            FieldDef::many2one("account_cash_basis_base_account_id", "account.account")
                .check_company(true)
                .string("Base Tax Received Account")
                .help("Account that will be set on lines created in cash basis journal entry and used to keep track of the tax base amount."),
            // Storno Accounting
            FieldDef::boolean("account_storno")
                .string("Storno accounting")
                .readonly(false)
                .store(true)
                .compute("_compute_account_storno"),
            FieldDef::boolean("display_account_storno").compute("_compute_display_account_storno"),
            // Multivat
            FieldDef::one2many("fiscal_position_ids", "account.fiscal.position", "company_id"),
            FieldDef::many2many("multi_vat_foreign_country_ids", "res.country", "", "", "")
                .string("Foreign Tax ID countries")
                .help("Countries for which the company has a Tax ID")
                .compute("_compute_multi_vat_foreign_country"),
            // Fiduciary mode
            FieldDef::boolean("quick_edit_mode_enabled").string("Quick encoding"),
            FieldDef::selection(
                "quick_edit_mode",
                selection(&[
                    ("out_invoices", "Customer Invoices"),
                    ("in_invoices", "Vendor Bills"),
                    ("out_and_in_invoices", "Customer Invoices and Vendor Bills"),
                ]),
            )
            .default(v!("out_and_in_invoices")),
            FieldDef::boolean("document_sequence_editable").string("Document's sequence editable"),
            FieldDef::boolean("set_to_review_documents").string("Review data"),
            // Separate account for allocation of discounts
            FieldDef::many2one("account_discount_income_allocation_id", "account.account")
                .string("Separate account for income discount"),
            FieldDef::many2one("account_discount_expense_allocation_id", "account.account")
                .string("Separate account for expense discount"),
            // Audit trail
            FieldDef::boolean("restrictive_audit_trail")
                .string("Restrictive Audit Trail")
                .tracking(true)
                .help("Enable this option to prevent deletion of journal item related logs"),
            FieldDef::boolean("force_restrictive_audit_trail").compute("_compute_force_restrictive_audit_trail"),
            // Autopost Wizard
            FieldDef::boolean("autopost_bills").string("Auto-validate bills").default(v!(true)),
            // Tax ex/included in prices
            FieldDef::selection(
                "account_price_include",
                selection(&[("tax_included", "Tax Included"), ("tax_excluded", "Tax Excluded")]),
            )
            .string("Default Sales Price Include")
            .default(v!("tax_excluded"))
            .required(true)
            .help("Default on whether the sales price used on the product and invoices with this Company includes its taxes."),
            FieldDef::char("company_vat_placeholder").compute("_compute_company_vat_placeholder"),
            company_default_for(
                FieldDef::many2one("income_account_id", "account.account").string("Income Account"),
                "income_account_id",
                "product.category",
                "property_account_income_categ_id",
            )
            .domain(DomainSpec::from(ACCOUNT_DOMAIN))
            .help("This account will be used when validating a customer invoice."),
            company_default_for(
                FieldDef::many2one("expense_account_id", "account.account").string("Expense Account"),
                "expense_account_id",
                "product.category",
                "property_account_expense_categ_id",
            )
            .domain(DomainSpec::from(ACCOUNT_DOMAIN))
            .help("The expense is accounted for when a vendor bill is validated, except in anglo-saxon accounting with perpetual inventory valuation in which case the expense (Cost of Goods Sold account) is recognized at the customer invoice validation."),
            company_default_for(
                FieldDef::many2one("receivable_account_id", "account.account").string("Receivable Account"),
                "receivable_account_id",
                "res.partner",
                "property_account_receivable_id",
            )
            .domain(DomainSpec::Static(v!([v!(["account_type", "=", "asset_receivable"])]))),
            company_default_for(
                FieldDef::many2one("payable_account_id", "account.account").string("Payable Account"),
                "payable_account_id",
                "res.partner",
                "property_account_payable_id",
            )
            .domain(DomainSpec::Static(v!([v!(["account_type", "=", "liability_payable"])]))),
            FieldDef::many2one("price_difference_account_id", "account.account")
                .string("Price Difference Account")
                .domain(DomainSpec::from(ACCOUNT_DOMAIN))
                .help("During perpetual valuation, this account will hold the price difference between the standard price and the bill price."),
            company_default_for(
                FieldDef::many2one("account_stock_valuation_id", "account.account")
                    .string("Stock Valuation Account"),
                "account_stock_valuation_id",
                "product.category",
                "property_stock_valuation_account_id",
            )
            .check_company(true),
            company_default_for(
                FieldDef::selection(
                    "inventory_valuation",
                    selection(&[("periodic", "Periodic (at closing)"), ("real_time", "Perpetual (at invoicing)")]),
                )
                .string("Valuation"),
                "inventory_valuation",
                "product.category",
                "property_valuation",
            )
            .default(v!("periodic")),
            company_default_for(
                FieldDef::many2one("account_stock_journal_id", "account.journal").string("Stock Journal"),
                "account_stock_journal_id",
                "product.category",
                "property_stock_journal",
            )
            .check_company(true),
            FieldDef::selection(
                "inventory_period",
                selection(&[("manual", "Manual"), ("daily", "Daily"), ("monthly", "Monthly")]),
            )
            .string("Inventory Period")
            .default(v!("manual"))
            .required(true),
            company_default_for(
                FieldDef::selection(
                    "cost_method",
                    selection(&[("standard", "Standard Price"), ("average", "Average Cost (AVCO)")]),
                )
                .string("Cost Method"),
                "cost_method",
                "product.category",
                "property_cost_method",
            )
            .default(v!("standard"))
            .required(true),
            // Cash Rounding default accounts
            company_default_for(
                FieldDef::many2one("cash_rounding_profit_account_id", "account.account"),
                "cash_rounding_profit_account_id",
                "account.cash.rounding",
                "profit_account_id",
            ),
            company_default_for(
                FieldDef::many2one("cash_rounding_loss_account_id", "account.account"),
                "cash_rounding_loss_account_id",
                "account.cash.rounding",
                "loss_account_id",
            ),
            // If company has Ledgers
            FieldDef::boolean("has_ledger").compute("_compute_has_ledger"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_next_batch_payment_communication", batch_payment::get_next_batch_payment_communication),
            Method::new(
                "_get_company_root_delegated_field_names",
                batch_payment::_get_company_root_delegated_field_names,
            ),
            Method::new("_check_audit_trail_restriction", checks::_check_audit_trail_restriction)
                .constrains(&["restrictive_audit_trail"]),
            Method::new("_check_fiscalyear_last_day", checks::_check_fiscalyear_last_day)
                .constrains(&["account_opening_move_id", "fiscalyear_last_day", "fiscalyear_last_month"]),
            Method::new(
                "_compute_force_restrictive_audit_trail",
                computes::_compute_force_restrictive_audit_trail,
            ),
            Method::new("_compute_domestic_fiscal_position_id", computes::_compute_domestic_fiscal_position_id)
                .depends(&[
                    "fiscal_position_ids",
                    "fiscal_position_ids.sequence",
                    "fiscal_position_ids.country_id",
                    "fiscal_position_ids.country_group_id",
                ]),
            Method::new(
                "_compute_account_fiscal_country_group_codes",
                computes::_compute_account_fiscal_country_group_codes,
            )
            .depends(&["account_fiscal_country_id"]),
            Method::new("_check_default_taxes_type", checks::_check_default_taxes_type)
                .constrains(&["account_sale_tax_id", "account_purchase_tax_id"]),
            Method::new("_compute_multi_vat_foreign_country", computes::_compute_multi_vat_foreign_country)
                .depends(&["fiscal_position_ids.foreign_vat"]),
            Method::new("_compute_account_tax_fiscal_country", computes::_compute_account_tax_fiscal_country)
                .depends(&["country_id", "parent_id.account_fiscal_country_id"]),
            Method::new(
                "_compute_account_enabled_tax_country_ids",
                computes::_compute_account_enabled_tax_country_ids,
            )
            .depends(&["account_fiscal_country_id"]),
            Method::new("_compute_vat_disabled_available", computes::_compute_vat_disabled_available)
                .depends(&["country_id"]),
            Method::new("_compute_vat_disabled", computes::_compute_vat_disabled).depends(&["parent_id"]),
            Method::new("_inverse_vat_disabled", computes::_inverse_vat_disabled),
            Method::new("_compute_invoice_terms_html", computes::_compute_invoice_terms_html)
                .depends(&["terms_type"]),
            Method::new("_compute_user_fiscalyear_lock_date", computes::_compute_user_fiscalyear_lock_date)
                .depends(&["fiscalyear_lock_date"])
                .depends_context(&["uid", "ignore_exceptions"]),
            Method::new("_compute_user_tax_lock_date", computes::_compute_user_tax_lock_date)
                .depends(&["tax_lock_date"])
                .depends_context(&["uid", "ignore_exceptions"]),
            Method::new("_compute_user_sale_lock_date", computes::_compute_user_sale_lock_date)
                .depends(&["sale_lock_date"])
                .depends_context(&["uid", "ignore_exceptions"]),
            Method::new("_compute_user_purchase_lock_date", computes::_compute_user_purchase_lock_date)
                .depends(&["purchase_lock_date"])
                .depends_context(&["uid", "ignore_exceptions"]),
            Method::new("_compute_user_hard_lock_date", computes::_compute_user_hard_lock_date)
                .depends(&["hard_lock_date"]),
            Method::new("_compute_account_storno", computes::_compute_account_storno)
                .depends(&["account_fiscal_country_id"]),
            Method::new("_compute_display_account_storno", computes::_compute_display_account_storno)
                .depends(&["account_fiscal_country_id"]),
            Method::new("_compute_qr_code", computes::_compute_qr_code),
            Method::new("_compute_has_ledger", computes::_compute_has_ledger),
            Method::new("_get_default_vat_disabled_tax", computes::_get_default_vat_disabled_tax),
            Method::new("_initiate_account_onboardings", batch_payment::_initiate_account_onboardings),
            Method::new("_get_batch_payment_sequence_values", batch_payment::_get_batch_payment_sequence_values),
            Method::new("_create_batch_payment_sequence", batch_payment::_create_batch_payment_sequence),
            Method::new("create", crud::create).create_multi(),
            Method::new("get_new_account_code", accounts::get_new_account_code),
            Method::new("reflect_code_prefix_change", accounts::reflect_code_prefix_change),
            Method::new(
                "_get_unreconciled_statement_lines_redirect_action",
                lock_dates::_get_unreconciled_statement_lines_redirect_action,
            ),
            Method::new(
                "_get_unreconciled_statement_lines_domain",
                lock_dates::_get_unreconciled_statement_lines_domain,
            ),
            Method::new("_validate_locks", lock_dates::_validate_locks),
            Method::new("_get_user_lock_date", lock_dates::_get_user_lock_date),
            Method::new("_get_user_fiscal_lock_date", lock_dates::_get_user_fiscal_lock_date),
            Method::new("_get_violated_soft_lock_date", lock_dates::_get_violated_soft_lock_date),
            Method::new("_get_lock_date_violations", lock_dates::_get_lock_date_violations),
            Method::new("_format_lock_dates", lock_dates::_format_lock_dates).model(),
            Method::new("_get_violated_lock_dates", lock_dates::_get_violated_lock_dates),
            Method::new("write", crud::write),
            Method::new("setting_init_bank_account_action", actions::setting_init_bank_account_action).model(),
            Method::new(
                "setting_init_credit_card_account_action",
                actions::setting_init_credit_card_account_action,
            )
            .model(),
            Method::new("_get_default_opening_move_values", accounts::_get_default_opening_move_values).model(),
            Method::new("opening_move_posted", accounts::opening_move_posted),
            Method::new("get_unaffected_earnings_account", accounts::get_unaffected_earnings_account),
            Method::new("_update_opening_move", accounts::_update_opening_move),
            Method::new("action_save_onboarding_sale_tax", actions::action_save_onboarding_sale_tax),
            Method::new("action_save_onboarding_company_data", actions::action_save_onboarding_company_data),
            Method::new("get_chart_of_accounts_or_fail", accounts::get_chart_of_accounts_or_fail),
            Method::new("install_l10n_modules", accounts::install_l10n_modules),
            Method::new("_existing_accounting", accounts::_existing_accounting),
            Method::new("_chart_template_selection", accounts::_chart_template_selection),
            Method::new("_action_check_hash_integrity", actions::_action_check_hash_integrity).model(),
            Method::new("_check_hash_integrity", hash_integrity::_check_hash_integrity),
            Method::new("_with_locked_records", hash_integrity::_with_locked_records).model(),
            Method::new("compute_fiscalyear_dates", hash_integrity::compute_fiscalyear_dates),
            Method::new("_compute_company_vat_placeholder", computes::_compute_company_vat_placeholder)
                .depends(&["country_id", "account_fiscal_country_id"]),
            Method::new("action_close_stock_valuation", stock::action_close_stock_valuation),
            Method::new("_get_accrual_candidate_lines", stock::_get_accrual_candidate_lines),
            Method::new("_get_accrual_data", stock::_get_accrual_data),
            Method::new("get_inventory_value", stock::get_inventory_value),
            Method::new("get_inventory_accounting_value", stock::get_inventory_accounting_value),
            Method::new("_action_close_stock_valuation", stock::_action_close_stock_valuation),
            Method::new("_cron_post_stock_valuation", stock::_cron_post_stock_valuation).model(),
            Method::new(
                "_get_inventory_valuation_products_domain",
                stock::_get_inventory_valuation_products_domain,
            ),
            Method::new("_get_inventory_valuation_products", stock::_get_inventory_valuation_products),
            Method::new("_get_accounts_by_product", stock::_get_accounts_by_product),
            Method::new("_get_extra_balance", stock::_get_extra_balance),
            Method::new("_get_stock_valuation_account_vals", stock::_get_stock_valuation_account_vals),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python file: the
/// range only extends `res.company` (the class itself is defined in the base
/// addon; the rest of the account class is unit account-mdl-company_3).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResCompany)]
}

// ---------------------------------------------------------------------------
// Field-definition helpers.
// ---------------------------------------------------------------------------

/// `[(value, label), ...]` as the static selection of a field.
pub(crate) fn selection(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(pairs.iter().map(|(value, label)| (value.to_string(), label.to_string())).collect())
}

/// `default=lambda self: fields.Date.today()` (company.py:177): the default
/// closure of `account_opening_date`.
fn account_opening_date_default() -> MethodSpec {
    MethodSpec::Default(Arc::new(|_recs: &Records| {
        Box::pin(async move { Ok(Value::Date(odoo_orm::fields_temporal::date_today())) })
            as odoo_orm::fields::BoxedFieldFuture<'_, Value>
    }))
}

/// `**company_default_for(fname, target_model, target_fname)` (res_company.py:19)
/// applied to a field under construction: the compute / inverse /
/// `compute_sql` closures of the `ir.default` sync and `compute_sudo=True`.
/// The `write_sequence=-10` ordering hint has no `FieldDef` slot (status
/// file); the data of every field of the class is listed in
/// [`COMPANY_DEFAULT_FOR`].
fn company_default_for(field: FieldDef, fname: &'static str, target_model: &'static str, target_fname: &'static str) -> FieldDef {
    field
        .compute(company_default_hook(fname, target_model, target_fname, HookKind::Compute))
        .inverse(company_default_hook(fname, target_model, target_fname, HookKind::Inverse))
        .compute_sudo(true)
        .compute_sql(company_default_compute_sql(fname, target_model, target_fname))
}

/// Which `company_default_for` closure a hook builds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HookKind {
    /// `_compute_from_ir_default` (res_company.py:21).
    Compute,
    /// `_inverse_to_ir_default` (res_company.py:30).
    Inverse,
}

/// The compute / inverse closure of a `company_default_for` field (the Python
/// helper builds one closure per field, capturing `fname`, `target_model` and
/// `target_fname`).
fn company_default_hook(fname: &'static str, target_model: &'static str, target_fname: &'static str, kind: HookKind) -> MethodSpec {
    fn wrap<'a>(
        recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
        fname: &'static str,
        target_model: &'static str,
        target_fname: &'static str,
        kind: HookKind,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        Box::pin(async move {
            match kind {
                HookKind::Compute => computes::compute_from_ir_default(recs, fname, target_model, target_fname).await?,
                HookKind::Inverse => computes::inverse_to_ir_default(recs, fname, target_model, target_fname).await?,
            }
            Ok(Ret::None)
        })
    }
    MethodSpec::Closure(Arc::new(move |recs, args, kwargs, cx| {
        wrap(recs, args, kwargs, cx, fname, target_model, target_fname, kind)
    }))
}

/// The `compute_sql` closure of a `company_default_for` field: the SQL
/// expression of the `ir.default` lookup (`_compute_sql_ir_default`,
/// res_company.py:36).
fn company_default_compute_sql(fname: &'static str, target_model: &'static str, target_fname: &'static str) -> odoo_orm::fields::ComputeSqlSpec {
    fn wrap<'a>(
        recs: &'a Records,
        table: &'a odoo_orm::query::TableSQL,
        fname: &'static str,
        target_model: &'static str,
        target_fname: &'static str,
    ) -> odoo_orm::fields::BoxedFieldFuture<'a, odoo_tools::sql::SQL> {
        Box::pin(async move { computes::compute_sql_ir_default(recs, table, fname, target_model, target_fname).await })
    }
    odoo_orm::fields::ComputeSqlSpec::Closure(Arc::new(move |recs, table| {
        wrap(recs, table, fname, target_model, target_fname)
    }))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use util::into_value;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = ResCompany;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.company".to_string()]);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResCompany.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "fiscalyear_last_day", "fiscalyear_last_month", "fiscalyear_lock_date", "tax_lock_date",
                "sale_lock_date", "purchase_lock_date", "hard_lock_date", "user_fiscalyear_lock_date",
                "user_tax_lock_date", "user_sale_lock_date", "user_purchase_lock_date", "user_hard_lock_date",
                "transfer_account_id", "expects_chart_of_accounts", "chart_template",
                "bank_account_code_prefix", "cash_account_code_prefix",
                "default_cash_difference_income_account_id", "default_cash_difference_expense_account_id",
                "account_journal_suspense_account_id", "account_journal_early_pay_discount_gain_account_id",
                "account_journal_early_pay_discount_loss_account_id", "transfer_account_code_prefix",
                "account_sale_tax_id", "account_purchase_tax_id", "account_purchase_receipt_fiscal_position_id",
                "tax_calculation_rounding_method", "currency_exchange_journal_id",
                "income_currency_exchange_account_id", "expense_currency_exchange_account_id",
                "anglo_saxon_accounting", "bank_journal_ids", "incoterm_id", "qr_code", "link_qr_code",
                "display_invoice_amount_total_words", "display_invoice_tax_company_currency",
                "account_use_credit_limit", "account_credit_limit", "batch_payment_sequence_id",
                "vat_check_vies", "account_opening_move_id", "account_opening_journal_id",
                "account_opening_date", "invoice_terms", "terms_type", "invoice_terms_html",
                "account_default_pos_receivable_account_id", "expense_accrual_account_id",
                "revenue_accrual_account_id", "automatic_entry_default_journal_id",
                "domestic_fiscal_position_id", "account_fiscal_country_id",
                "account_fiscal_country_group_codes", "account_enabled_tax_country_ids", "vat_disabled",
                "vat_disabled_available", "tax_exigibility", "tax_cash_basis_journal_id",
                "account_cash_basis_base_account_id", "account_storno", "display_account_storno",
                "fiscal_position_ids", "multi_vat_foreign_country_ids", "quick_edit_mode_enabled",
                "quick_edit_mode", "document_sequence_editable", "set_to_review_documents",
                "account_discount_income_allocation_id", "account_discount_expense_allocation_id",
                "restrictive_audit_trail", "force_restrictive_audit_trail", "autopost_bills",
                "account_price_include", "company_vat_placeholder", "income_account_id",
                "expense_account_id", "receivable_account_id", "payable_account_id",
                "price_difference_account_id", "account_stock_valuation_id", "inventory_valuation",
                "account_stock_journal_id", "inventory_period", "cost_method",
                "cash_rounding_profit_account_id", "cash_rounding_loss_account_id", "has_ledger",
            ]
        );
        // a few key derivations, as the Python source writes them
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // fiscalyear_last_day: default 31, required
        assert_eq!(field_of("fiscalyear_last_day").default.as_ref().and_then(MethodSpec::as_name), None);
        assert_eq!(field_of("fiscalyear_last_day").required, Some(true));
        // the five tracking lock dates
        for name in ["fiscalyear_lock_date", "tax_lock_date", "sale_lock_date", "purchase_lock_date", "hard_lock_date"] {
            assert!(field_of(name).has_tracking(), "{name} must be tracking=True");
        }
        // account_fiscal_country_id: store, editable, recursive
        let fiscal_country = field_of("account_fiscal_country_id");
        assert_eq!(fiscal_country.store, Some(true));
        assert_eq!(fiscal_country.readonly, Some(false));
        assert_eq!(fiscal_country.recursive, Some(true));
        // invoice_terms_html keeps its sanitize overrides
        let terms_html = field_of("invoice_terms_html");
        assert_eq!(terms_html.store, Some(true));
        assert_eq!(terms_html.readonly, Some(false));
        // the user lock date fields are plain computes
        assert!(field_of("user_fiscalyear_lock_date").store.is_none());
        assert!(field_of("has_ledger").compute.is_some());
    }

    #[test]
    fn test_company_default_for_fields_carry_the_sync_hooks() {
        let fields = ResCompany.fields();
        // every company_default_for field declares compute + inverse +
        // compute_sudo + compute_sql, and is listed in COMPANY_DEFAULT_FOR
        for (fname, target_model, target_fname) in COMPANY_DEFAULT_FOR {
            let field = fields.iter().find(|f| f.name == *fname).unwrap_or_else(|| panic!("missing field {fname}"));
            assert!(field.compute.is_some(), "{fname} must have a compute");
            assert!(field.inverse.is_some(), "{fname} must have an inverse");
            assert!(field.has_compute_sql(), "{fname} must have a compute_sql");
            assert_eq!(field.compute_sudo, Some(true));
            let _ = (target_model, target_fname);
        }
        assert_eq!(COMPANY_DEFAULT_FOR.len(), 11);
    }

    #[test]
    fn test_methods_are_all_registered_in_python_order() {
        let names: Vec<&str> = ResCompany.methods().iter().map(|m| m.name).collect();
        assert_eq!(names.len(), 70);
        // the head of the range, in file order
        assert_eq!(
            &names[..10],
            &[
                "get_next_batch_payment_communication",
                "_get_company_root_delegated_field_names",
                "_check_audit_trail_restriction",
                "_check_fiscalyear_last_day",
                "_compute_force_restrictive_audit_trail",
                "_compute_domestic_fiscal_position_id",
                "_compute_account_fiscal_country_group_codes",
                "_check_default_taxes_type",
                "_compute_multi_vat_foreign_country",
                "_compute_account_tax_fiscal_country",
            ]
        );
        // the lock-date block
        assert_eq!(names[33], "_validate_locks");
        assert_eq!(names[34], "_get_user_lock_date");
        assert_eq!(names[40], "write");
        // the tail of the range
        assert_eq!(names[64], "_cron_post_stock_valuation");
        assert_eq!(names[69], "_get_stock_valuation_account_vals");
        // every name is unique (a duplicated registration is a porting bug)
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn test_api_decorations() {
        // the @api.model methods of the range
        let expected: &[&str] = &[
            "_format_lock_dates",
            "setting_init_bank_account_action",
            "setting_init_credit_card_account_action",
            "_get_default_opening_move_values",
            "_action_check_hash_integrity",
            "_with_locked_records",
            "_cron_post_stock_valuation",
        ];
        let methods = ResCompany.methods();
        for name in expected {
            let method = methods.iter().find(|m| m.name == *name).unwrap();
            assert!(method.flags.model, "{name} must be @api.model");
        }
        // create is @api.model_create_multi
        assert!(methods.iter().find(|m| m.name == "create").unwrap().flags.create_multi);
        // the constraints
        let check_audit = methods.iter().find(|m| m.name == "_check_audit_trail_restriction").unwrap();
        assert_eq!(check_audit.flags.constrains, vec!["restrictive_audit_trail"]);
        let check_day = methods.iter().find(|m| m.name == "_check_fiscalyear_last_day").unwrap();
        assert_eq!(
            check_day.flags.constrains,
            vec!["account_opening_move_id", "fiscalyear_last_day", "fiscalyear_last_month"],
        );
        // the user lock date computes carry the depends_context
        let compute = methods.iter().find(|m| m.name == "_compute_user_fiscalyear_lock_date").unwrap();
        assert_eq!(compute.flags.depends, vec!["fiscalyear_lock_date".to_string()]);
        assert_eq!(
            compute.flags.depends_context,
            vec!["uid".to_string(), "ignore_exceptions".to_string()],
        );
    }

    #[test]
    fn test_defs_lists_the_extension() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().inherit, vec!["res.company".to_string()]);
    }

    #[test]
    fn test_constants_match_the_python_tables() {
        // SOFT_LOCK_DATE_FIELDS / LOCK_DATE_FIELDS (company.py:60-70)
        assert_eq!(SOFT_LOCK_DATE_FIELDS, &["fiscalyear_lock_date", "tax_lock_date", "sale_lock_date", "purchase_lock_date"]);
        assert_eq!(
            LOCK_DATE_FIELDS,
            &["fiscalyear_lock_date", "tax_lock_date", "sale_lock_date", "purchase_lock_date", "hard_lock_date"],
        );
        // the storno sets (company.py:55-56)
        assert!(STORNO_MANDATORY_COUNTRIES.contains(&"PL"));
        assert!(!STORNO_OPTIONAL_COUNTRIES.contains(&"PL"));
        assert_eq!(STORNO_MANDATORY_COUNTRIES.len(), 12);
        assert_eq!(STORNO_OPTIONAL_COUNTRIES.len(), 5);
        assert_eq!(INTEGRITY_HASH_BATCH_SIZE, 1000);
        assert_eq!(MAX_HASH_VERSION, 4);
        // MONTH_SELECTION: the twelve months, numbered as strings
        assert_eq!(MONTH_SELECTION[0], ("1", "January"));
        assert_eq!(MONTH_SELECTION[11], ("12", "December"));
        assert_eq!(MONTH_SELECTION.len(), 12);
    }

    // -- the pure helpers of the submodules ---------------------------------

    #[test]
    fn test_get_new_account_code_matches_the_python_arithmetic() {
        use accounts::get_new_account_code_impl;
        // the standard prefix change: '5120' with prefix '512' -> '550'
        assert_eq!(get_new_account_code_impl("5120", "512", "550"), "5500");
        // zero-stripping and re-padding
        assert_eq!(get_new_account_code_impl("51000", "51", "55"), "55000");
        assert_eq!(get_new_account_code_impl("400000", "4", "5"), "500000");
        // a code not starting with the old prefix: `replace` is a no-op and
        // `rjust` leaves an already-wider code unchanged
        assert_eq!(get_new_account_code_impl("999999", "40", "10"), "10999999");
        // an already longer code is not padded
        assert_eq!(get_new_account_code_impl("512000", "512", "550"), "550000");
    }

    #[test]
    fn test_month_days_matches_calendar_monthrange() {
        use util::month_days;
        assert_eq!(month_days(2026, 12), 31);
        assert_eq!(month_days(2026, 4), 30);
        assert_eq!(month_days(2026, 2), 28);
        assert_eq!(month_days(2024, 2), 29); // leap year
        assert_eq!(month_days(2026, 1), 31);
    }

    #[test]
    fn test_ref_vat_examples() {
        assert_eq!(util::ref_vat("fr"), Some("FR23334175221"));
        assert_eq!(util::ref_vat("be"), Some("BE0477472701"));
        assert_eq!(util::ref_vat("xx"), None);
    }

    // -- the registered methods on a no-database fixture --------------------

    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    /// A minimal `res.company` class carrying the fields the tested methods
    /// read, on a null-cursor environment (no database).
    fn company_recs() -> Records {
        let mut class = ModelClass::new(
            "res.company",
            ModelMeta {
                inherit: vec!["res.company".into()],
                ..ModelMeta::new("res.company")
            },
        );
        let mut fields = Vec::new();
        fields.push(FieldDef::id());
        fields.push(FieldDef::integer("fiscalyear_last_day").default(v!(31)).required(true));
        fields.push(FieldDef::selection("fiscalyear_last_month", selection(MONTH_SELECTION)).default(v!("12")));
        fields.push(FieldDef::date("account_opening_date"));
        fields.push(FieldDef::char("bank_account_code_prefix"));
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("res.company", &name);
            class.fields.insert(name, field);
        }
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in ResCompany.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods))))
            .collect();
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("res.company", Arc::new(class));
        let env = Environment::null_cursor(Arc::new(registry));
        env.model("res.company").browse(vec![odoo_orm::identifiers::Id::Db(1)])
    }

    #[tokio::test]
    async fn test_get_new_account_code_through_the_registered_method() {
        let recs = company_recs();
        let ret = recs
            .call("get_new_account_code", &[v!("5120"), v!("512"), v!("550")], &Object::new())
            .await
            .unwrap();
        assert_eq!(into_value(ret), v!("5500"));
    }

    #[tokio::test]
    async fn test_get_unreconciled_statement_lines_domain_shape() {
        let recs = company_recs();
        let ret = recs
            .call("_get_unreconciled_statement_lines_domain", &[v!("2026-12-31")], &Object::new())
            .await
            .unwrap();
        assert_eq!(
            into_value(ret),
            v!([
                v!(["company_id", "child_of", v!([1])]),
                v!(["is_reconciled", "=", false]),
                v!(["date", "<=", "2026-12-31"]),
                v!(["move_id.state", "in", v!(["draft", "posted"])]),
            ])
        );
    }

    #[tokio::test]
    async fn test_get_batch_payment_sequence_values() {
        let recs = company_recs();
        let ret = recs.call("_get_batch_payment_sequence_values", &[], &Object::new()).await.unwrap();
        assert_eq!(
            into_value(ret),
            v!({
                "name": "Group Payments Number Sequence",
                "implementation": "no_gap",
                "padding": 5,
                "use_date_range": true,
                "company_id": 1,
                "prefix": "GROUP/%(range_year)s/",
            })
        );
    }

    /// A cached `res.company` record with the given fiscal-year values (the
    /// `account_opening_date` stays falsy, like a company without one).
    async fn company_with_fiscalyear(day: i64, month: &str) -> Records {
        let recs = company_recs();
        recs.new_record(
            vals! {"fiscalyear_last_day": day, "fiscalyear_last_month": month, "account_opening_date": false},
            None,
            None,
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn test_compute_fiscalyear_dates_calendar_year() {
        // `date_utils.get_fiscal_year(2026-05-10, day=31, month=12)` is the
        // calendar year (see the date_utils tests of odoo-tools)
        let recs = company_with_fiscalyear(31, "12").await;
        let ret = recs
            .call(
                "compute_fiscalyear_dates",
                &[v!(chrono::NaiveDate::from_ymd_opt(2026, 5, 10).unwrap())],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            into_value(ret),
            v!({
                "date_from": chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                "date_to": chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
            })
        );
    }

    #[tokio::test]
    async fn test_check_fiscalyear_last_day_accepts_and_rejects() {
        // day 31 of month 12 is valid
        let recs = company_with_fiscalyear(31, "12").await;
        recs.call("_check_fiscalyear_last_day", &[], &Object::new()).await.unwrap();
        // day 32 of month 12 is refused
        let recs = company_with_fiscalyear(32, "12").await;
        let error = recs.call("_check_fiscalyear_last_day", &[], &Object::new()).await.unwrap_err();
        assert_eq!(error.to_string(), "Invalid fiscal year last day");
        // the 29th of February is always allowed (the user's intentions for a
        // `fiscalyear_last_year` are unknown)
        let recs = company_with_fiscalyear(29, "2").await;
        recs.call("_check_fiscalyear_last_day", &[], &Object::new()).await.unwrap();
        // ... and so is the last day of February of a common year
        let recs = company_with_fiscalyear(28, "2").await;
        recs.call("_check_fiscalyear_last_day", &[], &Object::new()).await.unwrap();
        // ... but not the 30th
        let recs = company_with_fiscalyear(30, "2").await;
        let error = recs.call("_check_fiscalyear_last_day", &[], &Object::new()).await.unwrap_err();
        assert_eq!(error.to_string(), "Invalid fiscal year last day");
    }
}
