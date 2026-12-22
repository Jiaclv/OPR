//! Port of `AccountPayment` (`odoo/addons/account/models/account_payment.py`
//! lines 7-1320): the `ModelDef` description of `account.payment` — meta,
//! fields and method registration (unit account-mdl-account_payment). The
//! method bodies live in the sibling submodules.
//!
//! The Python class attributes are carried by the meta since 2026-12-22:
//! `_explanation` (`ModelMeta::explanation`), the two class-level
//! `models.Index` objects (`ModelMeta::index`, account_payment.py:239-240),
//! and the `tracking=True` of the fields (`FieldDef::tracking`).

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::fields::{DomainSpec, FieldDef, IndexSpec, MethodSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_orm::table_objects::TableObject;

use super::{helpers, compute, crud, actions, selection};

/// The `selection` of `account.account.account_type`
/// (account_account.py:66-88): the port of the related field
/// `outstanding_account_type` needs the values written out (the registry does
/// not copy the selection of the target field yet) — the constant belongs to
/// the account_account unit; transcribed here (see the status file).
static ACCOUNT_TYPE_SELECTION: &[(&str, &str)] = &[
    ("asset_receivable", "Receivable"),
    ("asset_cash", "Bank and Cash"),
    ("asset_current", "Current Assets"),
    ("asset_non_current", "Non-current Assets"),
    ("asset_prepayments", "Prepayments"),
    ("asset_fixed", "Fixed Assets"),
    ("liability_payable", "Payable"),
    ("liability_credit_card", "Credit Card"),
    ("liability_current", "Current Liabilities"),
    ("liability_non_current", "Non-current Liabilities"),
    ("equity", "Equity"),
    ("equity_unaffected", "Current Year Earnings"),
    ("equity_retained", "Retained Earnings"),
    ("income", "Income"),
    ("income_other", "Other Income"),
    ("expense", "Expenses"),
    ("expense_other", "Other Expenses"),
    ("expense_depreciation", "Depreciation"),
    ("expense_direct_cost", "Cost of Revenue"),
    ("off_balance", "Off-Balance Sheet"),
];

/// `default=fields.Date.context_today` (account_payment.py:17): the default
/// closure of the `date` field.
fn date_context_today_default() -> MethodSpec {
    MethodSpec::Default(Arc::new(|recs: &Records| {
        Box::pin(async move {
            let date = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
            Ok(Value::Date(date))
        }) as odoo_orm::fields::BoxedFieldFuture<'_, Value>
    }))
}

/// `class AccountPayment(models.Model)` (account_payment.py:7): represents
/// incoming (customer) or outgoing (vendor) payments. It handles the actual
/// transfer of money and is used to reconcile open invoices or bills.
/// `_name = 'account.payment'`, with
/// `_inherit = ['mail.thread.main.attachment', 'mail.activity.mixin']`.
pub struct AccountPayment;

impl ModelDef for AccountPayment {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = ['mail.thread.main.attachment', 'mail.activity.mixin']`
        // with `_name` kept (the redefinition case of contract §4).
        ModelMeta {
            inherit: vec!["mail.thread.main.attachment".into(), "mail.activity.mixin".into()],
            ..ModelMeta::new("account.payment")
                .description("Payment") // _description
                // `_explanation` (account_payment.py:11)
                .explanation(
                    "Represents incoming (customer) or outgoing (vendor) payments. It handles the actual transfer of money and is used to reconcile open invoices or bills.",
                )
                .order("date desc, name desc") // _order
                // `_check_company_auto = True` (account_payment.py:13)
                .check_company_auto(true)
                // `_check_amount_not_negative = models.Constraint(...)` (L235)
                .sql_constraint(SqlConstraint::new(
                    "_check_amount_not_negative",
                    "CHECK(amount >= 0.0)",
                    "The payment amount cannot be negative.",
                ))
                // the class-level `models.Index` attributes (L239-240); the
                // name of the SQL object is the attribute without its leading
                // underscore (`TableObject.__set_name__`)
                .index(TableObject::index("journal_id_company_id_idx", "(journal_id, company_id)"))
                .index(TableObject::index("unmatched_idx", "(journal_id, company_id) WHERE is_matched IS NOT TRUE"))
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // == Business fields ==
            FieldDef::char("name").string("Number").compute("_compute_name").store(true),
            FieldDef::date("date").required(true).default(date_context_today_default()).tracking(true), // `tracking=True` (account_payment.py:17)
            FieldDef::many2one("move_id", "account.move").string("Journal Entry")
                .index(true)
                .copy(false)
                .check_company(true),
            FieldDef::many2one("journal_id", "account.journal")
                .string("Journal")
                .compute("_compute_journal_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .check_company(true)
                // `index=False` — covered by
                // account_payment_journal_id_company_id_idx (L28)
                .index(false)
                .required(true),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .compute("_compute_company_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .index(true)
                .required(true),
            FieldDef::selection(
                "state",
                selection(&[
                    ("draft", "Draft"),
                    ("paid", "Paid"),
                    ("reconciled", "Reconciled"),
                    ("canceled", "Canceled"),
                    ("rejected", "Rejected"),
                ]),
            )
            .required(true)
            .default(v!("draft"))
            .compute("_compute_state")
            .store(true)
            .readonly(false)
            .copy(false)
            .tracking(true), // `tracking=True` (account_payment.py:48)
            FieldDef::boolean("is_reconciled").string("Is Reconciled").store(true)
                .compute("_compute_reconciliation_status"),
            FieldDef::boolean("is_matched").string("Is Matched With a Bank Statement").store(true)
                .compute("_compute_reconciliation_status"),
            FieldDef::boolean("is_sent").string("Is Sent").readonly(true).copy(false),
            FieldDef::many2many("available_partner_bank_ids", "res.partner.bank", "", "", "")
                .compute("_compute_available_partner_bank_ids"),
            FieldDef::many2many("available_return_partner_bank_ids", "res.partner.bank", "", "", "")
                .compute("_compute_available_partner_bank_ids"),
            FieldDef::many2one("partner_bank_id", "res.partner.bank")
                .string("Recipient Bank Account")
                .readonly(false)
                .store(true)
                .compute("_compute_partner_bank_id")
                .domain(DomainSpec::from("[('id', 'in', available_partner_bank_ids)]"))
                .check_company(true)
                .ondelete("restrict")
                .tracking(true), // `tracking=True` (account_payment.py:65)
            FieldDef::many2one("return_partner_bank_id", "res.partner.bank")
                .string("Returns Bank Account")
                .compute("_compute_return_partner_bank_id")
                .readonly(false)
                .store(true)
                .domain(DomainSpec::from("[('id', 'in', available_return_partner_bank_ids)]"))
                .check_company(true)
                .ondelete("restrict"),
            FieldDef::html("qr_code").string("QR Code URL").compute("_compute_qr_code"),
            FieldDef::many2one("paired_internal_transfer_payment_id", "account.payment")
                .index(IndexSpec::BTreeNotNull)
                .help("When an internal transfer is posted, a paired payment is created. They are cross referenced through this field")
                .copy(false),
            FieldDef::char("transaction_uuid").string("Transaction ID")
                .compute("_compute_transaction_uuid")
                .store(true)
                .index(true)
                .help("Unique transaction identifier assigned by the initiating party"),
            // == Payment methods fields ==
            FieldDef::many2one("payment_method_line_id", "account.payment.method.line")
                .string("Payment Method")
                .readonly(false)
                .store(true)
                .copy(false)
                .compute("_compute_payment_method_line_id")
                .domain(DomainSpec::from("[('id', 'in', available_payment_method_line_ids)]"))
                .help("Manual: Pay or Get paid by any method outside of Odoo.\nPayment Providers: Each payment provider has its own Payment Method. Request a transaction on/to a card thanks to a payment token saved by the partner when buying or subscribing online.\nCheck: Pay bills by check and print it from Odoo.\nBatch Deposit: Collect several customer checks at once generating and submitting a batch deposit to your bank. Module account_batch_payment is necessary.\nSEPA Credit Transfer: Pay in the SEPA zone by submitting a SEPA Credit Transfer file to your bank. Module account_iso20022 is necessary.\nSEPA Direct Debit: Get paid in the SEPA zone thanks to a mandate your partner will have granted to you. Module account_iso20022 is necessary.\nU.S. ISO20022: Pay in the US by submitting an ISO20022 file to your bank. Module account_iso20022 is necessary.\n"),
            FieldDef::many2many(
                "available_payment_method_line_ids",
                "account.payment.method.line",
                "",
                "",
                "",
            )
            .compute("_compute_payment_method_line_fields"),
            FieldDef::many2one("payment_method_id", "account.payment.method")
                .string("Method")
                .related("payment_method_line_id.payment_method_id")
                .store(true)
                .index(true)
                .tracking(true), // `tracking=True` (account_payment.py:112)
            FieldDef::many2many("available_journal_ids", "account.journal", "", "", "")
                .compute("_compute_available_journal_ids"),
            FieldDef::monetary("amount", "currency_id"),
            FieldDef::selection(
                "payment_type",
                selection(&[("outbound", "Send"), ("inbound", "Receive")]),
            )
            .string("Payment Type")
            .default(v!("inbound"))
            .required(true)
            .tracking(true), // `tracking=True` (account_payment.py:125)
            FieldDef::selection(
                "partner_type",
                selection(&[("customer", "Customer"), ("supplier", "Vendor")]),
            )
            .default(v!("customer"))
            .required(true)
            .tracking(true), // `tracking=True` (account_payment.py:129)
            FieldDef::char("memo").string("Memo").inverse("_inverse_memo").tracking(true), // `tracking=True` (account_payment.py:130)
            FieldDef::char("payment_reference").string("Payment Reference")
                .copy(false)
                .help("Reference of the document used to issue this payment. Eg. check number, file name, etc.")
                .tracking(true), // `tracking=True` (account_payment.py:131)
            FieldDef::many2one("currency_id", "res.currency")
                .string("Currency")
                .compute("_compute_currency_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .help("The payment's currency."),
            FieldDef::many2one("company_currency_id", "res.currency")
                .string("Company Currency")
                .related("company_id.currency_id"),
            FieldDef::many2one("partner_id", "res.partner")
                .string("Customer/Vendor")
                .ondelete("restrict")
                .check_company(true)
                .tracking(true), // `tracking=True` (account_payment.py:143)
            FieldDef::many2one("commercial_partner_id", "res.partner")
                .string("Commercial Entity")
                .compute("_compute_commercial_partner_id")
                .store(true)
                .readonly(true)
                .index(true)
                .ondelete("restrict")
                .check_company(true),
            FieldDef::many2one("outstanding_account_id", "account.account")
                .string("Outstanding Account")
                .store(true)
                .index(IndexSpec::BTreeNotNull)
                .compute("_compute_outstanding_account_id")
                .check_company(true),
            // Python: `fields.Selection(related='outstanding_account_id.account_type')`
            // — the selection values are the target field's, written out here.
            FieldDef::selection("outstanding_account_type", selection(ACCOUNT_TYPE_SELECTION))
                .related("outstanding_account_id.account_type"),
            FieldDef::many2one("destination_account_id", "account.account")
                .string("Destination Account")
                .store(true)
                .readonly(false)
                .compute("_compute_destination_account_id")
                .domain(DomainSpec::from(
                    "[('account_type', 'in', ('asset_receivable', 'liability_payable'))]",
                ))
                .index(IndexSpec::BTreeNotNull)
                .check_company(true),
            // == Stat buttons ==
            // contains the invoice even if they don't have a journal entry and
            // are not reconciled
            FieldDef::many2many(
                "invoice_ids",
                "account.move",
                "account_move__account_payment",
                "payment_id",
                "invoice_id",
            )
            .string("Invoices")
            .copy(false),
            FieldDef::many2many("reconciled_invoice_ids", "account.move", "", "", "")
                .string("Reconciled Invoices")
                .compute("_compute_stat_buttons_from_reconciliation")
                .search("_search_reconciled_invoice_ids")
                .help("Invoices whose journal items have been reconciled with these payments."),
            FieldDef::integer("reconciled_invoices_count").string("# Reconciled Invoices")
                .compute("_compute_stat_buttons_from_reconciliation"),
            // used to determine label 'invoice' or 'credit note' in view
            FieldDef::selection(
                "reconciled_invoices_type",
                selection(&[("credit_note", "Credit Note"), ("invoice", "Invoice")]),
            )
            .compute("_compute_stat_buttons_from_reconciliation"),
            FieldDef::many2many("reconciled_bill_ids", "account.move", "", "", "")
                .string("Reconciled Bills")
                .compute("_compute_stat_buttons_from_reconciliation")
                .search("_search_reconciled_invoice_ids")
                .help("Invoices whose journal items have been reconciled with these payments."),
            FieldDef::integer("reconciled_bills_count").string("# Reconciled Bills")
                .compute("_compute_stat_buttons_from_reconciliation"),
            FieldDef::many2many(
                "reconciled_statement_line_ids",
                "account.bank.statement.line",
                "",
                "",
                "",
            )
            .string("Reconciled Bank Transactions")
            .compute("_compute_stat_buttons_from_reconciliation")
            .help("Bank transactions matched to this payment"),
            FieldDef::integer("reconciled_statement_lines_count")
                .string("# Reconciled Bank Transactions")
                .compute("_compute_stat_buttons_from_reconciliation"),
            // == Display purpose fields ==
            FieldDef::char("payment_method_code").related("payment_method_line_id.code"),
            FieldDef::char("payment_receipt_title").compute("_compute_payment_receipt_title"),
            FieldDef::boolean("need_cancel_request").related("move_id.need_cancel_request"),
            // used to know whether the field `partner_bank_id` needs to be displayed or not in the payments form views
            FieldDef::boolean("show_partner_bank_account").compute("_compute_show_require_partner_bank"),
            // used to know whether the field `partner_bank_id` needs to be required or not in the payments form views
            FieldDef::boolean("require_partner_bank_account").compute("_compute_show_require_partner_bank"),
            FieldDef::char("country_code").related("company_id.account_fiscal_country_id.code"),
            FieldDef::monetary("amount_signed", "currency_id")
                .compute("_compute_amount_signed")
                .help("Negative value of amount field if payment_type is outbound")
                .tracking(true), // `tracking=True` (account_payment.py:226)
            FieldDef::monetary("amount_company_currency_signed", "company_currency_id")
                .compute("_compute_amount_company_currency_signed")
                .store(true),
            // used to get and display duplicate move warning if partner, amount and date match existing payments
            FieldDef::many2many("duplicate_payment_ids", "account.payment", "", "", "")
                .compute("_compute_duplicate_payment_ids"),
            FieldDef::json("alerts").compute("_compute_alerts"),
            FieldDef::one2many("attachment_ids", "ir.attachment", "res_id").string("Attachments"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // == HELPERS (account_payment.py:246-445) ==
            Method::new("_get_valid_payment_account_types", helpers::_get_valid_payment_account_types).model(),
            Method::new("_seek_for_lines", helpers::_seek_for_lines),
            Method::new("_get_valid_liquidity_accounts", helpers::_get_valid_liquidity_accounts),
            Method::new("_valid_payment_states", helpers::_valid_payment_states),
            Method::new(
                "_get_aml_default_display_name_list",
                helpers::_get_aml_default_display_name_list,
            ),
            Method::new("_prepare_move_withholding_lines", helpers::_prepare_move_withholding_lines),
            Method::new("_prepare_move_liquidity_lines", helpers::_prepare_move_liquidity_lines),
            Method::new("_prepare_move_counterpart_lines", helpers::_prepare_move_counterpart_lines),
            Method::new("_prepare_move_lines_per_type", helpers::_prepare_move_lines_per_type),
            Method::new("_prepare_move_line_default_vals", helpers::_prepare_move_line_default_vals),
            // == COMPUTE METHODS (account_payment.py:447-923) ==
            Method::new("_compute_name", compute::_compute_name)
                .depends(&["move_id.name", "state"]),
            Method::new("_compute_commercial_partner_id", compute::_compute_commercial_partner_id)
                .depends(&["partner_id"]),
            Method::new("_compute_journal_id", compute::_compute_journal_id)
                .depends(&["company_id", "partner_id"]),
            Method::new("_compute_company_id", compute::_compute_company_id).depends(&["journal_id"]),
            Method::new("_compute_state", compute::_compute_state).depends(&[
                "reconciled_invoice_ids.payment_state",
                "reconciled_bill_ids.payment_state",
                "move_id.line_ids.amount_residual",
            ]),
            Method::new("_compute_reconciliation_status", compute::_compute_reconciliation_status)
                .depends(&[
                    "move_id.line_ids.amount_residual",
                    "move_id.line_ids.amount_residual_currency",
                    "move_id.line_ids.account_id",
                    "state",
                ]),
            Method::new("_compute_transaction_uuid", compute::_compute_transaction_uuid),
            Method::new("_get_method_codes_using_bank_account", compute::_get_method_codes_using_bank_account).model(),
            Method::new("_get_method_codes_needing_bank_account", compute::_get_method_codes_needing_bank_account).model(),
            Method::new("action_open_business_doc", compute::action_open_business_doc),
            Method::new("_compute_show_require_partner_bank", compute::_compute_show_require_partner_bank)
                .depends(&["payment_method_code"]),
            Method::new(
                "_compute_amount_company_currency_signed",
                compute::_compute_amount_company_currency_signed,
            )
            .depends(&[
                "move_id.amount_total_signed",
                "amount",
                "payment_type",
                "currency_id",
                "date",
                "company_id",
                "company_currency_id",
            ]),
            Method::new("_compute_amount_signed", compute::_compute_amount_signed)
                .depends(&["amount", "payment_type"]),
            Method::new(
                "_compute_available_partner_bank_ids",
                compute::_compute_available_partner_bank_ids,
            )
            .depends(&["partner_id", "company_id", "payment_type"]),
            Method::new("_compute_partner_bank_id", compute::_compute_partner_bank_id)
                .depends(&["available_partner_bank_ids", "journal_id"]),
            Method::new(
                "_compute_return_partner_bank_id",
                compute::_compute_return_partner_bank_id,
            )
            .depends(&["available_return_partner_bank_ids", "journal_id"]),
            Method::new("_compute_payment_method_line_id", compute::_compute_payment_method_line_id)
                .depends(&["available_payment_method_line_ids"]),
            Method::new(
                "_compute_payment_method_line_fields",
                compute::_compute_payment_method_line_fields,
            )
            .depends(&["payment_type", "journal_id", "currency_id"]),
            Method::new("_compute_available_journal_ids", compute::_compute_available_journal_ids)
                .depends(&["payment_type"]),
            Method::new("_get_payment_method_codes_to_exclude", compute::_get_payment_method_codes_to_exclude),
            Method::new("_compute_currency_id", compute::_compute_currency_id).depends(&["journal_id"]),
            Method::new("_compute_outstanding_account_id", compute::_compute_outstanding_account_id)
                .depends(&["payment_method_line_id"]),
            Method::new("_compute_destination_account_id", compute::_compute_destination_account_id)
                .depends(&["journal_id", "partner_id", "partner_type"]),
            Method::new("_compute_qr_code", compute::_compute_qr_code).depends(&[
                "partner_bank_id",
                "amount",
                "memo",
                "currency_id",
                "journal_id",
                "move_id.state",
                "payment_method_line_id",
                "payment_type",
            ]),
            Method::new(
                "_compute_stat_buttons_from_reconciliation",
                compute::_compute_stat_buttons_from_reconciliation,
            )
            .depends(&["move_id.line_ids.matched_debit_ids", "move_id.line_ids.matched_credit_ids", "invoice_ids"]),
            Method::new("_compute_payment_receipt_title", compute::_compute_payment_receipt_title)
                .depends(&["payment_type", "partner_type"]),
            Method::new("_compute_duplicate_payment_ids", compute::_compute_duplicate_payment_ids)
                .depends(&["partner_id", "amount", "date", "payment_type"]),
            Method::new("_compute_alerts", compute::_compute_alerts).depends(&["company_id"]),
            Method::new("_search_reconciled_invoice_ids", compute::_search_reconciled_invoice_ids),
            Method::new("_fetch_duplicate_reference", compute::_fetch_duplicate_reference),
            // == ONCHANGE METHODS (account_payment.py:929-933) ==
            Method::new("_inverse_memo", actions::_inverse_memo),
            // == CONSTRAINT METHODS (account_payment.py:939-958) ==
            Method::new("_check_payment_method_line_id", actions::_check_payment_method_line_id)
                .constrains(&["payment_method_line_id"]),
            Method::new("_check_move_id", actions::_check_move_id).constrains(&["state", "move_id"]),
            // == LOW-LEVEL METHODS (account_payment.py:964-1065) ==
            Method::new("create", crud::create).create_multi(),
            Method::new("_get_outstanding_account", crud::_get_outstanding_account),
            Method::new("write", crud::write),
            Method::new("unlink", crud::unlink),
            Method::new("_compute_display_name", actions::_compute_display_name)
                .depends(&["move_id.name"]),
            Method::new("copy_data", crud::copy_data),
            Method::new("_message_mail_after_hook", crud::_message_mail_after_hook),
            // == SYNCHRONIZATION account.payment -> account.move (L1067-1190) ==
            Method::new("_synchronize_to_moves", crud::_synchronize_to_moves),
            Method::new(
                "_get_trigger_fields_to_synchronize",
                crud::_get_trigger_fields_to_synchronize,
            )
            .model(),
            Method::new("_generate_journal_entry", crud::_generate_journal_entry),
            Method::new("_generate_move_vals", crud::_generate_move_vals),
            Method::new(
                "_get_payment_receipt_report_values",
                crud::_get_payment_receipt_report_values,
            ),
            // == BUSINESS METHODS (account_payment.py:1192-1320) ==
            Method::new("mark_as_sent", actions::mark_as_sent),
            Method::new("unmark_as_sent", actions::unmark_as_sent),
            Method::new("action_post", actions::action_post),
            Method::new("action_validate", actions::action_validate),
            Method::new("action_reject", actions::action_reject),
            Method::new("action_cancel", actions::action_cancel),
            Method::new("action_print_receipt", actions::action_print_receipt),
            Method::new("button_request_cancel", actions::button_request_cancel),
            Method::new("action_draft", actions::action_draft),
            Method::new("button_open_invoices", actions::button_open_invoices),
            Method::new("button_open_bills", actions::button_open_bills),
            Method::new("button_open_statement_lines", actions::button_open_statement_lines),
            Method::new("button_open_journal_entry", actions::button_open_journal_entry),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = AccountPayment.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "date", "move_id", "journal_id", "company_id", "state", "is_reconciled",
                "is_matched", "is_sent", "available_partner_bank_ids",
                "available_return_partner_bank_ids", "partner_bank_id", "return_partner_bank_id",
                "qr_code", "paired_internal_transfer_payment_id", "transaction_uuid",
                "payment_method_line_id", "available_payment_method_line_ids", "payment_method_id",
                "available_journal_ids", "amount", "payment_type", "partner_type", "memo",
                "payment_reference", "currency_id", "company_currency_id", "partner_id",
                "commercial_partner_id", "outstanding_account_id", "outstanding_account_type",
                "destination_account_id", "invoice_ids", "reconciled_invoice_ids",
                "reconciled_invoices_count", "reconciled_invoices_type", "reconciled_bill_ids",
                "reconciled_bills_count", "reconciled_statement_line_ids",
                "reconciled_statement_lines_count", "payment_method_code",
                "payment_receipt_title", "need_cancel_request", "show_partner_bank_account",
                "require_partner_bank_account", "country_code", "amount_signed",
                "amount_company_currency_signed", "duplicate_payment_ids", "alerts",
                "attachment_ids",
            ]
        );
        // a few key derivations, as the Python source writes them
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        assert_eq!(field_of("date").required, Some(true));
        assert!(field_of("date").default.is_some());
        // `state`: required, default 'draft', compute, stored, editable, not copied
        let state = field_of("state");
        assert_eq!(state.required, Some(true));
        assert!(state.default.is_some());
        assert_eq!(state.store, Some(true));
        assert_eq!(state.readonly, Some(false));
        assert_eq!(state.copy, Some(false));
        // `payment_type` / `partner_type` defaults
        let payment_type = field_of("payment_type");
        assert!(matches!(payment_type.default, Some(odoo_orm::fields::MethodSpec::Static(ref v)) if *v == v!("inbound")));
        let partner_type = field_of("partner_type");
        assert!(matches!(partner_type.default, Some(odoo_orm::fields::MethodSpec::Static(ref v)) if *v == v!("customer")));
        // `amount`: Monetary on currency_id
        assert_eq!(field_of("amount").ty, odoo_orm::fields::FieldType::Monetary);
        // related fields keep their paths
        assert_eq!(
            field_of("payment_method_id").related.as_deref(),
            Some("payment_method_line_id.payment_method_id")
        );
        assert_eq!(
            field_of("company_currency_id").related.as_deref(),
            Some("company_id.currency_id")
        );
        // the m2m table of `invoice_ids` is explicit
        assert_eq!(field_of("invoice_ids").args.comodel(), Some("account.move"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = AccountPayment.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_valid_payment_account_types", "_seek_for_lines",
                "_get_valid_liquidity_accounts", "_valid_payment_states",
                "_get_aml_default_display_name_list", "_prepare_move_withholding_lines",
                "_prepare_move_liquidity_lines", "_prepare_move_counterpart_lines",
                "_prepare_move_lines_per_type", "_prepare_move_line_default_vals",
                "_compute_name", "_compute_commercial_partner_id", "_compute_journal_id",
                "_compute_company_id", "_compute_state", "_compute_reconciliation_status",
                "_compute_transaction_uuid", "_get_method_codes_using_bank_account",
                "_get_method_codes_needing_bank_account", "action_open_business_doc",
                "_compute_show_require_partner_bank", "_compute_amount_company_currency_signed",
                "_compute_amount_signed", "_compute_available_partner_bank_ids",
                "_compute_partner_bank_id", "_compute_return_partner_bank_id",
                "_compute_payment_method_line_id", "_compute_payment_method_line_fields",
                "_compute_available_journal_ids", "_get_payment_method_codes_to_exclude",
                "_compute_currency_id", "_compute_outstanding_account_id",
                "_compute_destination_account_id", "_compute_qr_code",
                "_compute_stat_buttons_from_reconciliation", "_compute_payment_receipt_title",
                "_compute_duplicate_payment_ids", "_compute_alerts",
                "_search_reconciled_invoice_ids", "_fetch_duplicate_reference", "_inverse_memo",
                "_check_payment_method_line_id", "_check_move_id", "create",
                "_get_outstanding_account", "write", "unlink", "_compute_display_name",
                "copy_data", "_message_mail_after_hook", "_synchronize_to_moves",
                "_get_trigger_fields_to_synchronize", "_generate_journal_entry",
                "_generate_move_vals", "_get_payment_receipt_report_values", "mark_as_sent",
                "unmark_as_sent", "action_post", "action_validate", "action_reject",
                "action_cancel", "action_print_receipt", "button_request_cancel", "action_draft",
                "button_open_invoices", "button_open_bills", "button_open_statement_lines",
                "button_open_journal_entry",
            ]
        );
        // the decorators: `@api.model` / `@api.model_create_multi` / `@api.constrains`
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert!(flags_of("_get_valid_payment_account_types").model);
        assert!(flags_of("_get_method_codes_using_bank_account").model);
        assert!(flags_of("_get_method_codes_needing_bank_account").model);
        assert!(flags_of("_get_trigger_fields_to_synchronize").model);
        assert!(flags_of("create").create_multi);
        assert_eq!(
            flags_of("_check_payment_method_line_id").constrains,
            vec!["payment_method_line_id"],
        );
        assert_eq!(flags_of("_check_move_id").constrains, vec!["state", "move_id"]);
        // the compute dependencies of two representative methods
        let depends_of = |name: &str| methods.iter().find(|m| m.name == name).unwrap().flags.depends.clone();
        assert_eq!(
            depends_of("_compute_name"),
            vec!["move_id.name".to_string(), "state".to_string()],
        );
        assert_eq!(
            depends_of("_compute_destination_account_id"),
            vec!["journal_id".to_string(), "partner_id".to_string(), "partner_type".to_string()],
        );
    }
}
