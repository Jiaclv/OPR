//! Port of `class ResConfigSettings` (`odoo/addons/account/models/
//! res_config_settings.py` lines 8-347, unit account-mdl-product): the
//! accounting extension of the settings transient model — the fields plus the
//! registration of its methods. The method bodies live in the sibling
//! [`super::config_settings_methods`] module.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::config_settings_methods;

/// The `selection` of the related selection fields whose target field is
/// defined on `res.company` by the account addon (the port's registry does
/// not copy the selection of the target field yet — written out, like the
/// `outstanding_account_type` field of unit account-mdl-account_payment).
fn selection_of(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(
        pairs.iter().map(|(value, label)| (value.to_string(), label.to_string())).collect(),
    )
}

/// `class ResConfigSettings(models.TransientModel)` (res_config_settings.py:8):
/// the accounting settings.
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension of the transient `res.config.settings`
        ModelMeta::extending(&["res.config.settings"]).transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::boolean("has_accounting_entries").compute("_compute_has_chart_of_accounts"),
            FieldDef::many2one("currency_id", "res.currency")
                .string("Currency")
                .help("Main currency of the company.")
                .related("company_id.currency_id")
                .required(true)
                .readonly(false),
            FieldDef::many2one("currency_exchange_journal_id", "account.journal")
                .string("Currency Exchange Journal")
                .help("The accounting journal where automatic exchange differences will be registered")
                .related("company_id.currency_exchange_journal_id")
                .readonly(false)
                .check_company(true)
                .domain(DomainSpec::from("[('type', '=', 'general')]")),
            FieldDef::many2one("income_currency_exchange_account_id", "account.account")
                .string("Gain Exchange Rate Account")
                .related("company_id.income_currency_exchange_account_id")
                .readonly(false)
                .check_company(true)
                .domain(DomainSpec::from("[('internal_group', '=', 'income')]")),
            FieldDef::boolean("income_currency_exchange_account_active")
                .string("Gain Exchange Rate Account Active")
                .related("income_currency_exchange_account_id.active"),
            FieldDef::many2one("expense_currency_exchange_account_id", "account.account")
                .string("Loss Exchange Rate Account")
                .related("company_id.expense_currency_exchange_account_id")
                .readonly(false)
                .check_company(true)
                .domain(DomainSpec::from("[('account_type', 'in', ('expense', 'expense_other'))]")),
            FieldDef::boolean("expense_currency_exchange_account_active")
                .string("Loss Exchange Rate Account Active")
                .related("expense_currency_exchange_account_id.active"),
            FieldDef::boolean("has_chart_of_accounts")
                .string("Company has a chart of accounts")
                .compute("_compute_has_chart_of_accounts"),
            // `selection=lambda self: self.env.company._chart_template_selection()`:
            // the port's SelectionSpec takes a method name; the lambda is
            // registered as `_selection_chart_template` on the settings model
            // (see the status file).
            FieldDef::selection("chart_template", SelectionSpec::Method("_selection_chart_template"))
                // `default=lambda self: self.env.company.chart_template`
                .default(MethodSpec::Default(Arc::new(|recs: &Records| {
                    Box::pin(async move {
                        let company = recs.env().company().await?;
                        company.get("chart_template").await
                    }) as odoo_orm::fields::BoxedFieldFuture<'_, Value>
                }))),
            FieldDef::many2one("sale_tax_id", "account.tax")
                .string("Default Sale Tax")
                .related("company_id.account_sale_tax_id")
                .readonly(false)
                .check_company(true),
            FieldDef::many2one("purchase_tax_id", "account.tax")
                .string("Default Purchase Tax")
                .related("company_id.account_purchase_tax_id")
                .readonly(false)
                .check_company(true),
            // `related='company_id.account_price_include'` (company.py:295-296):
            // the target's selection, written out
            FieldDef::selection(
                "account_price_include",
                selection_of(&[("tax_included", "Tax Included"), ("tax_excluded", "Tax Excluded")]),
            )
            .string("Default Sales Price Include")
            .help("Default on whether the sales price used on the product and invoices with this Company includes its taxes.")
            .related("company_id.account_price_include")
            .readonly(false)
            .required(true),
            FieldDef::boolean("vat_disabled")
                .string("Not Subject to VAT")
                .related("company_id.vat_disabled")
                .readonly(false),
            // Technical field to hide / show the `vat_disabled`
            FieldDef::boolean("vat_disabled_available")
                .string("Not Subject to VAT Available")
                .related("company_id.vat_disabled_available"),
            // `related='company_id.tax_calculation_rounding_method'`
            // (company.py:132-135): the target's selection, written out
            FieldDef::selection(
                "tax_calculation_rounding_method",
                selection_of(&[
                    ("round_globally", "Round per Tax"),
                    ("round_per_line", "Round per Line"),
                ]),
            )
            .string("Tax calculation rounding method")
            .related("company_id.tax_calculation_rounding_method")
            .readonly(false),
            FieldDef::many2one("account_journal_suspense_account_id", "account.account")
                .string("Bank Suspense")
                .help("Bank Transactions are posted immediately after import or synchronization. Their counterparty is the bank suspense account.\nReconciliation replaces the latter by the definitive account(s).")
                .related("company_id.account_journal_suspense_account_id")
                .readonly(false)
                .check_company(true)
                .domain(DomainSpec::from(
                    "[('account_type', 'in', ('asset_current', 'liability_current'))]",
                )),
            FieldDef::boolean("account_journal_suspense_account_active")
                .string("Bank Suspense Account Active")
                .related("account_journal_suspense_account_id.active"),
            FieldDef::many2one("transfer_account_id", "account.account")
                .string("Internal Transfer")
                .help("Intermediary account used when moving from a liquidity account to another.")
                .related("company_id.transfer_account_id")
                .readonly(false)
                .check_company(true)
                .domain(DomainSpec::Static(v!([
                    v!(["reconcile", "=", true]),
                    v!(["account_type", "=", "asset_current"]),
                ]))),
            FieldDef::boolean("transfer_account_active")
                .string("Internal Transfer Account Active")
                .related("transfer_account_id.active"),
            FieldDef::boolean("module_account_accountant").string("Accounting"),
            // `implied_group='account.group_cash_rounding'` has no FieldDef
            // slot yet (see the status file)
            FieldDef::boolean("group_cash_rounding").string("Total Rounding"),
            // `config_parameter='account.show_sale_receipts'` has no FieldDef
            // slot yet (see the status file)
            FieldDef::boolean("show_sale_receipts").string("Sale Receipt"),
            FieldDef::boolean("module_account_budget").string("Budget Management"),
            FieldDef::boolean("module_account_payment").string("Invoice Online Payment"),
            FieldDef::boolean("module_account_check_printing")
                .string("Allow check printing and deposits"),
            FieldDef::boolean("module_account_batch_payment")
                .string("Use batch payments")
                .help("This allows you grouping payments into a single batch and eases the reconciliation process.\n-This installs the account_batch_payment module."),
            FieldDef::boolean("module_account_iso20022").string("SEPA Credit Transfer / ISO20022"),
            FieldDef::boolean("module_account_sepa_direct_debit").string("Use SEPA Direct Debit"),
            FieldDef::boolean("module_account_bank_statement_import_qif").string("Import .qif files"),
            FieldDef::boolean("module_currency_rate_live").string("Automatic Currency Rates"),
            FieldDef::boolean("module_account_intrastat").string("Intrastat"),
            FieldDef::boolean("module_account_avatax").string("AvaTax"),
            FieldDef::boolean("module_product_margin").string("Allow Product Margin"),
            FieldDef::boolean("module_account_extract").string("Document Digitization"),
            FieldDef::boolean("module_account_invoice_extract")
                .string("Invoice Digitization")
                .compute("_compute_module_account_invoice_extract")
                .readonly(false)
                .store(true),
            FieldDef::boolean("module_account_bank_statement_extract")
                .string("Bank Statement Digitization")
                .compute("_compute_module_account_bank_statement_extract")
                .readonly(false)
                .store(true),
            FieldDef::boolean("module_account_loan_extract")
                .string("Loans Digitization")
                .compute("_compute_module_account_loan_extract")
                .readonly(false)
                .store(true),
            FieldDef::boolean("module_snailmail_account").string("Snailmail"),
            FieldDef::boolean("module_account_peppol").string("PEPPOL Invoicing"),
            FieldDef::boolean("module_l10n_eu_account_vies")
                .string("VAT number validation with VIES"),
            FieldDef::boolean("tax_exigibility")
                .string("Cash Basis")
                .related("company_id.tax_exigibility")
                .readonly(false),
            FieldDef::many2one("tax_cash_basis_journal_id", "account.journal")
                .string("Tax Cash Basis Journal")
                .related("company_id.tax_cash_basis_journal_id")
                .readonly(false)
                .check_company(true),
            FieldDef::many2one("account_cash_basis_base_account_id", "account.account")
                .string("Base Tax Received Account")
                .related("company_id.account_cash_basis_base_account_id")
                .readonly(false)
                .check_company(true),
            FieldDef::boolean("account_cash_basis_base_account_active")
                .string("Base Tax Received Account Active")
                .related("account_cash_basis_base_account_id.active"),
            // no comodel_name in the Python: the comodel of the related
            // target (`res.company.account_fiscal_country_id`, company.py:211-213)
            FieldDef::many2one("account_fiscal_country_id", "res.country")
                .string("Fiscal Country Code")
                .related("company_id.account_fiscal_country_id")
                .readonly(false)
                .store(false),
            FieldDef::boolean("qr_code")
                .string("Display SEPA QR-code")
                .related("company_id.qr_code")
                .readonly(false),
            FieldDef::boolean("link_qr_code")
                .string("Display Link QR-code")
                .related("company_id.link_qr_code")
                .readonly(false),
            FieldDef::many2one("incoterm_id", "account.incoterms")
                .string("Default incoterm")
                .help("International Commercial Terms are a series of predefined commercial terms used in international transactions.")
                .related("company_id.incoterm_id")
                .readonly(false),
            FieldDef::html("invoice_terms")
                .string("Terms & Conditions")
                .related("company_id.invoice_terms")
                .readonly(false),
            FieldDef::html("invoice_terms_html")
                .string("Terms & Conditions as a Web page")
                .related("company_id.invoice_terms_html")
                .readonly(false),
            // `related='company_id.terms_type'` (company.py:180-181): the
            // target's selection, written out
            FieldDef::selection(
                "terms_type",
                selection_of(&[
                    ("plain", "Add a Note"),
                    ("html", "Add a link to a Web Page"),
                ]),
            )
            .related("company_id.terms_type")
            .readonly(false),
            FieldDef::boolean("display_invoice_amount_total_words")
                .string("Total amount of invoice in words")
                .related("company_id.display_invoice_amount_total_words")
                .readonly(false),
            FieldDef::boolean("display_invoice_tax_company_currency")
                .string("Taxes in company currency")
                .related("company_id.display_invoice_tax_company_currency")
                .readonly(false),
            FieldDef::boolean("preview_ready")
                .string("Display preview button")
                .compute("_compute_terms_preview"),
            // `config_parameter='account.use_invoice_terms'` has no FieldDef
            // slot yet (see the status file)
            FieldDef::boolean("use_invoice_terms").string("Default Terms & Conditions"),
            FieldDef::boolean("account_use_credit_limit")
                .string("Sales Credit Limit")
                .help("Enable the use of credit limit on partners.")
                .related("company_id.account_use_credit_limit")
                .readonly(false),
            FieldDef::float("account_default_credit_limit")
                .string("Default Credit Limit")
                .help("This is the default credit limit that will be used on partners that do not have a specific limit on them.")
                .readonly(false)
                .related("company_id.account_credit_limit"),
            FieldDef::boolean("vat_check_vies")
                .string("Verify VAT Numbers")
                .related("company_id.vat_check_vies")
                .readonly(false),
            // Technical field to hide country specific fields from accounting configuration
            FieldDef::char("country_code")
                .related("company_id.account_fiscal_country_id.code")
                .readonly(true),
            // Storno Accounting
            FieldDef::boolean("account_storno")
                .string("Storno accounting")
                .related("company_id.account_storno")
                .readonly(false),
            FieldDef::boolean("display_account_storno")
                .related("company_id.display_account_storno"),
            // Allows for the use of a different delivery address
            // `implied_group='account.group_delivery_invoice_address'` has no
            // FieldDef slot yet (see the status file)
            FieldDef::boolean("group_sale_delivery_address").string("Customer Addresses"),
            // Quick encoding (fiduciary mode)
            FieldDef::boolean("quick_edit_mode_enabled")
                .string("Quick encoding")
                .related("company_id.quick_edit_mode_enabled")
                .readonly(false),
            // `related='company_id.quick_edit_mode'` (company.py:266-272):
            // the target's selection, written out
            FieldDef::selection(
                "quick_edit_mode",
                selection_of(&[
                    ("out_invoices", "Customer Invoices"),
                    ("in_invoices", "Vendor Bills"),
                    ("out_and_in_invoices", "Customer Invoices and Vendor Bills"),
                ]),
            )
            .related("company_id.quick_edit_mode")
            .readonly(false),
            FieldDef::boolean("document_sequence_editable")
                .string("Document's sequence editable")
                .related("company_id.document_sequence_editable")
                .readonly(false),
            FieldDef::boolean("set_to_review_documents")
                .string("Review data")
                .related("company_id.set_to_review_documents")
                .readonly(false),
            FieldDef::many2one("account_journal_early_pay_discount_loss_account_id", "account.account")
                .string("Early Discount Loss")
                .help("Account for the difference amount after the expense discount has been granted")
                .related("company_id.account_journal_early_pay_discount_loss_account_id")
                .readonly(false)
                .check_company(true)
                .domain(DomainSpec::from(
                    "[('account_type', 'in', ('expense', 'expense_other', 'income', 'income_other'))]",
                )),
            FieldDef::boolean("account_journal_early_pay_discount_loss_account_active")
                .string("Early Discount Loss Account Active")
                .related("account_journal_early_pay_discount_loss_account_id.active"),
            FieldDef::many2one("account_journal_early_pay_discount_gain_account_id", "account.account")
                .string("Early Discount Gain")
                .help("Account for the difference amount after the income discount has been granted")
                .related("company_id.account_journal_early_pay_discount_gain_account_id")
                .readonly(false)
                .check_company(true)
                .domain(DomainSpec::from(
                    "[('account_type', 'in', ('income', 'income_other', 'expense', 'expense_other'))]",
                )),
            FieldDef::boolean("account_journal_early_pay_discount_gain_account_active")
                .string("Early Discount Gain Account Active")
                .related("account_journal_early_pay_discount_gain_account_id.active"),
            // Accounts for allocation of discounts
            FieldDef::many2one("account_discount_income_allocation_id", "account.account")
                .string("Vendor Bills Discounts Account")
                .related("company_id.account_discount_income_allocation_id")
                .readonly(false)
                .domain(DomainSpec::from(
                    "[('account_type', 'in', ('income', 'income_other', 'expense', 'expense_other'))]",
                )),
            FieldDef::boolean("account_discount_income_allocation_active")
                .string("Vendor Bills Discounts Account Active")
                .related("account_discount_income_allocation_id.active"),
            FieldDef::many2one("account_discount_expense_allocation_id", "account.account")
                .string("Customer Invoices Discounts Account")
                .related("company_id.account_discount_expense_allocation_id")
                .readonly(false)
                .domain(DomainSpec::from(
                    "[('account_type', 'in', ('income', 'income_other', 'expense', 'expense_other'))]",
                )),
            FieldDef::boolean("account_discount_expense_allocation_active")
                .string("Customer Invoices Discounts Account Active")
                .related("account_discount_expense_allocation_id.active"),
            // PEPPOL
            // technical field used for showing the Peppol settings conditionally
            FieldDef::boolean("is_account_peppol_eligible")
                .string("PEPPOL eligible")
                .compute("_compute_is_account_peppol_eligible"),
            // Audit trail
            FieldDef::boolean("restrictive_audit_trail")
                .string("Restricted Audit Trail")
                .related("company_id.restrictive_audit_trail")
                .readonly(false),
            FieldDef::boolean("force_restrictive_audit_trail")
                .string("Forced Audit Trail")
                .related("company_id.force_restrictive_audit_trail")
                .readonly(false),
            // Autopost of bills
            FieldDef::boolean("autopost_bills")
                .related("company_id.autopost_bills")
                .readonly(false),
            // no comodel_name in the Python: the comodel of the related
            // target (`res.company.income_account_id`, company.py:304)
            FieldDef::many2one("income_account_id", "account.account")
                .related("company_id.income_account_id")
                .readonly(false)
                .check_company(true),
            FieldDef::boolean("income_account_active")
                .string("Income Account Active")
                .related("income_account_id.active"),
            // no comodel_name in the Python: `account.account` likewise
            // (company.py:311)
            FieldDef::many2one("expense_account_id", "account.account")
                .related("company_id.expense_account_id")
                .readonly(false)
                .check_company(true),
            FieldDef::boolean("expense_account_active")
                .string("Expense Account Active")
                .related("expense_account_id.active"),
            // Cash rounding default accounts
            FieldDef::many2one("cash_rounding_profit_account_id", "account.account")
                .related("company_id.cash_rounding_profit_account_id")
                .domain(DomainSpec::from("[('internal_group', '=', 'income')]"))
                .readonly(false)
                .check_company(true),
            FieldDef::many2one("cash_rounding_loss_account_id", "account.account")
                .related("company_id.cash_rounding_loss_account_id")
                .domain(DomainSpec::from("[('internal_group', '=', 'expense')]"))
                .readonly(false)
                .check_company(true),
        ]
    }

    fn methods(&self) -> Vec<odoo_orm::method::Method> {
        vec![
            // the registered form of the `selection=lambda` of `chart_template`
            Method::new("_selection_chart_template", _selection_chart_template),
            Method::new(
                "_compute_is_account_peppol_eligible",
                config_settings_methods::compute_is_account_peppol_eligible,
            )
            .depends(&["country_code"]),
            Method::new("set_values", config_settings_methods::set_values),
            Method::new("reload_template", config_settings_methods::reload_template),
            // @api.depends('company_id')
            Method::new(
                "_compute_has_chart_of_accounts",
                config_settings_methods::compute_has_chart_of_accounts,
            )
            .depends(&["company_id"]),
            // @api.depends('module_account_extract')
            Method::new(
                "_compute_module_account_invoice_extract",
                config_settings_methods::compute_module_account_invoice_extract,
            )
            .depends(&["module_account_extract"]),
            Method::new(
                "_compute_module_account_bank_statement_extract",
                config_settings_methods::compute_module_account_bank_statement_extract,
            )
            .depends(&["module_account_extract"]),
            Method::new(
                "_compute_module_account_loan_extract",
                config_settings_methods::compute_module_account_loan_extract,
            )
            .depends(&["module_account_extract"]),
            // @api.onchange('group_analytic_accounting')
            Method::new("onchange_analytic_accounting", config_settings_methods::onchange_analytic_accounting)
                .onchange(&["group_analytic_accounting"]),
            // @api.onchange('module_account_budget')
            Method::new("onchange_module_account_budget", config_settings_methods::onchange_module_account_budget)
                .onchange(&["module_account_budget"]),
            // @api.onchange('tax_exigibility')
            Method::new("_onchange_tax_exigibility", config_settings_methods::onchange_tax_exigibility)
                .onchange(&["tax_exigibility"]),
            // @api.depends('terms_type')
            Method::new("_compute_terms_preview", config_settings_methods::compute_terms_preview)
                .depends(&["terms_type"]),
            Method::new("action_update_terms", config_settings_methods::action_update_terms),
            Method::new("action_eu_oss_tax_mapping", config_settings_methods::action_eu_oss_tax_mapping),
        ]
    }
}

odoo_orm::method! {
    /// The body of the `selection=lambda self:
    /// self.env.company._chart_template_selection()` of `chart_template`: the
    /// registered helper the `SelectionSpec::Method` names (see the field
    /// comment).
    pub async fn _selection_chart_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        use super::call_value;
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        let selection = call_value(&company, "_chart_template_selection", &[], &Object::new()).await?;
        Ok(Ret::Value(selection))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::PEPPOL_LIST;

    #[test]
    fn test_meta_is_a_transient_extension() {
        let def = ResConfigSettings;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.config.settings".to_string()]);
        // the Python class extends `models.TransientModel`
        assert!(meta.transient);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResConfigSettings.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "has_accounting_entries",
                "currency_id",
                "currency_exchange_journal_id",
                "income_currency_exchange_account_id",
                "income_currency_exchange_account_active",
                "expense_currency_exchange_account_id",
                "expense_currency_exchange_account_active",
                "has_chart_of_accounts",
                "chart_template",
                "sale_tax_id",
                "purchase_tax_id",
                "account_price_include",
                "vat_disabled",
                "vat_disabled_available",
                "tax_calculation_rounding_method",
                "account_journal_suspense_account_id",
                "account_journal_suspense_account_active",
                "transfer_account_id",
                "transfer_account_active",
                "module_account_accountant",
                "group_cash_rounding",
                "show_sale_receipts",
                "module_account_budget",
                "module_account_payment",
                "module_account_check_printing",
                "module_account_batch_payment",
                "module_account_iso20022",
                "module_account_sepa_direct_debit",
                "module_account_bank_statement_import_qif",
                "module_currency_rate_live",
                "module_account_intrastat",
                "module_account_avatax",
                "module_product_margin",
                "module_account_extract",
                "module_account_invoice_extract",
                "module_account_bank_statement_extract",
                "module_account_loan_extract",
                "module_snailmail_account",
                "module_account_peppol",
                "module_l10n_eu_account_vies",
                "tax_exigibility",
                "tax_cash_basis_journal_id",
                "account_cash_basis_base_account_id",
                "account_cash_basis_base_account_active",
                "account_fiscal_country_id",
                "qr_code",
                "link_qr_code",
                "incoterm_id",
                "invoice_terms",
                "invoice_terms_html",
                "terms_type",
                "display_invoice_amount_total_words",
                "display_invoice_tax_company_currency",
                "preview_ready",
                "use_invoice_terms",
                "account_use_credit_limit",
                "account_default_credit_limit",
                "vat_check_vies",
                "country_code",
                "account_storno",
                "display_account_storno",
                "group_sale_delivery_address",
                "quick_edit_mode_enabled",
                "quick_edit_mode",
                "document_sequence_editable",
                "set_to_review_documents",
                "account_journal_early_pay_discount_loss_account_id",
                "account_journal_early_pay_discount_loss_account_active",
                "account_journal_early_pay_discount_gain_account_id",
                "account_journal_early_pay_discount_gain_account_active",
                "account_discount_income_allocation_id",
                "account_discount_income_allocation_active",
                "account_discount_expense_allocation_id",
                "account_discount_expense_allocation_active",
                "is_account_peppol_eligible",
                "restrictive_audit_trail",
                "force_restrictive_audit_trail",
                "autopost_bills",
                "income_account_id",
                "income_account_active",
                "expense_account_id",
                "expense_account_active",
                "cash_rounding_profit_account_id",
                "cash_rounding_loss_account_id",
            ]
        );
        // a few key derivations, as the Python source writes them
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        assert_eq!(
            field_of("currency_id").related.as_deref(),
            Some("company_id.currency_id")
        );
        assert_eq!(field_of("currency_id").required, Some(true));
        assert_eq!(
            field_of("module_account_invoice_extract")
                .compute
                .as_ref()
                .and_then(MethodSpec::as_name),
            Some("_compute_module_account_invoice_extract")
        );
        assert_eq!(field_of("module_account_invoice_extract").store, Some(true));
        assert_eq!(field_of("module_account_invoice_extract").readonly, Some(false));
        assert_eq!(field_of("country_code").readonly, Some(true));
        assert_eq!(
            field_of("country_code").related.as_deref(),
            Some("company_id.account_fiscal_country_id.code")
        );
        assert!(field_of("chart_template").search.is_none());
        // the related selection fields carry the selection of their target
        let terms_type = field_of("terms_type");
        assert!(matches!(
            &terms_type.args,
            odoo_orm::fields::FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. }
                if pairs.len() == 2 && pairs[0].0 == "plain"
        ));
        // the PEPPOL list is used by the compute of `is_account_peppol_eligible`
        assert_eq!(
            field_of("is_account_peppol_eligible")
                .compute
                .as_ref()
                .and_then(MethodSpec::as_name),
            Some("_compute_is_account_peppol_eligible")
        );
        assert_eq!(PEPPOL_LIST.len(), 55);
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResConfigSettings.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                // the registered form of the `selection=lambda` of chart_template
                "_selection_chart_template",
                "_compute_is_account_peppol_eligible",
                "set_values",
                "reload_template",
                "_compute_has_chart_of_accounts",
                "_compute_module_account_invoice_extract",
                "_compute_module_account_bank_statement_extract",
                "_compute_module_account_loan_extract",
                "onchange_analytic_accounting",
                "onchange_module_account_budget",
                "_onchange_tax_exigibility",
                "_compute_terms_preview",
                "action_update_terms",
                "action_eu_oss_tax_mapping",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert_eq!(flags_of("onchange_analytic_accounting").onchange, vec!["group_analytic_accounting"]);
        assert_eq!(flags_of("_onchange_tax_exigibility").onchange, vec!["tax_exigibility"]);
        assert_eq!(flags_of("_compute_terms_preview").depends, vec!["terms_type"]);
        assert_eq!(flags_of("_compute_is_account_peppol_eligible").depends, vec!["country_code"]);
    }
}
