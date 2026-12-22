//! Port of `AccountJournal` (`odoo/addons/account/models/account_journal.py`
//! lines 37-1424): the `ModelDef` description of `account.journal` — meta,
//! fields and method registration. The method bodies live in the sibling
//! submodules.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldArgs, FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

use super::checks;
use super::compute;
use super::crud;
use super::defaults;
use super::methods;
use super::payment_information;

/// `class AccountJournal(models.Model)` (account_journal.py:37): a journal
/// groups financial transactions; every accounting entry must be posted in a
/// specific journal. It controls the default accounts and the transaction
/// sequencing.
pub struct AccountJournal;

impl ModelDef for AccountJournal {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = ['portal.mixin', 'mail.alias.mixin.optional', 'mail.thread',
        //              'mail.activity.mixin']` with `_name` kept (the redefinition
        // case of §4).
        ModelMeta {
            inherit: vec![
                "portal.mixin".into(),
                "mail.alias.mixin.optional".into(),
                "mail.thread".into(),
                "mail.activity.mixin".into(),
            ],
            ..ModelMeta::new("account.journal")
                .description("Journal")
                .order("sequence, type, code")
                // `_check_company_auto = True` (account_journal.py:47)
                .check_company_auto(true)
                .sql_constraint(SqlConstraint::new(
                    "_code_company_uniq",
                    "unique (company_id, code)",
                    "Journal codes must be unique per company.",
                ))
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name")
                .string("Journal Name")
                .required(true)
                .translate(true),
            FieldDef::char("name_placeholder").compute("_compute_name_placeholder"),
            FieldDef::char("code")
                .string("Sequence Prefix")
                .compute("_compute_code")
                .readonly(false)
                .store(true)
                .required(true)
                .precompute(true)
                .help("Shorter name used for display. The journal entries of this journal will also be named using this prefix by default."),
            FieldDef::boolean("active")
                .default(v!(true))
                .help("Set active to false to hide the Journal without removing it."),
            FieldDef::selection(
                "type",
                SelectionSpec::Static(vec![
                    ("sale".into(), "Sales".into()),
                    ("purchase".into(), "Purchase".into()),
                    ("cash".into(), "Cash".into()),
                    ("bank".into(), "Bank".into()),
                    ("credit".into(), "Credit Card".into()),
                    ("general".into(), "Miscellaneous".into()),
                ]),
            )
            .required(true)
            .help(
                "\n        Select 'Sale' for customer invoices journals.\n        Select 'Purchase' for vendor bills journals.\n        Select 'Cash', 'Bank' or 'Credit Card' for journals that are used in customer or vendor payments.\n        Select 'General' for miscellaneous operations journals.\n        ",
            ),
            FieldDef::boolean("is_self_billing")
                .string("Self Billing")
                .help(
                    "This journal is for self-billing invoices. Invoices will be created using a different sequence per partner.",
                ),
            FieldDef::char("default_account_type")
                .string("Default Account Type")
                .compute("_compute_default_account_type"),
            // `domain=_get_default_account_domain` (account_journal.py:117): the
            // domain is the model method, dispatched by name like the Python
            // callable.
            FieldDef::many2one("default_account_id", "account.account")
                .check_company(true)
                .copy(false)
                .ondelete("restrict")
                .index(IndexSpec::BTreeNotNull)
                .string("Default Account")
                .domain(DomainSpec::Callable(Arc::new(
                    |recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut odoo_orm::method::MethodCtx| {
                        Box::pin(recs.call("_get_default_account_domain", args, kwargs))
                    },
                ))),
            FieldDef::boolean("default_account_active")
                .related("default_account_id.active")
                .string("Default Account Active"),
            FieldDef::many2one("suspense_account_id", "account.account")
                .check_company(true)
                .ondelete("restrict")
                .readonly(false)
                .store(true)
                .index(IndexSpec::BTreeNotNull)
                .compute("_compute_suspense_account_id")
                .help(
                    "Bank statements transactions will be posted on the suspense account until the final reconciliation allowing finding the right account.",
                )
                .string("Suspense Account")
                .domain("[('account_type', '=', 'asset_current')]"),
            FieldDef::boolean("suspense_account_active")
                .related("suspense_account_id.active")
                .string("Suspense Account Active"),
            FieldDef::many2one("non_deductible_account_id", "account.account")
                .check_company(true)
                .string("Private Share Account")
                .readonly(false)
                .store(true)
                .index(IndexSpec::BTreeNotNull)
                .help("Account used to register the private part of mixed expenses."),
            FieldDef::boolean("non_deductible_account_active")
                .related("non_deductible_account_id.active")
                .string("Private Share Account Active"),
            FieldDef::boolean("restrict_mode_hash_table")
                .string("Secure Posted Entries with Hash")
                .help(
                    "If ticked, when an entry is posted, we retroactively hash all moves in the sequence from the entry back to the last hashed entry. The hash can also be performed on demand by the Secure Entries wizard.",
                ),
            FieldDef::integer("sequence")
                .help("Used to order Journals in the dashboard view")
                .default(v!(10)),
            FieldDef::selection(
                "invoice_reference_type",
                SelectionSpec::Static(vec![
                    ("partner".into(), "Based on Customer".into()),
                    ("invoice".into(), "Based on Invoice".into()),
                ]),
            )
            .string("Communication Type")
            .required(true)
            .default(v!("invoice"))
            .help(
                "You can set here the default communication that will appear on customer invoices, once validated, to help the customer to refer to that particular invoice when making the payment.",
            ),
            FieldDef::selection(
                "invoice_reference_model",
                SelectionSpec::Static(vec![
                    ("odoo".into(), "Full Reference (INV/2024/00001)".into()),
                    ("euro".into(), "European (RF83INV202400001)".into()),
                    ("number".into(), "Numbers only (202400001)".into()),
                ]),
            )
            .string("Communication Standard")
            .required(true)
            .default("_default_invoice_reference_model")
            .help(
                "You can choose different models for each type of reference. The default one is the Odoo reference.",
            ),
            FieldDef::many2one("currency_id", "res.currency")
                .help("The currency used to enter statement")
                .string("Currency"),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .required(true)
                .readonly(true)
                .index(true)
                .default("_default_company_id")
                .help("Company related to this journal"),
            FieldDef::char("country_code")
                .related("company_id.account_fiscal_country_id.code")
                .readonly(true),
            FieldDef::json("account_fiscal_country_group_codes")
                .related("company_id.account_fiscal_country_group_codes"),
            FieldDef::boolean("refund_sequence")
                .string("Dedicated Credit Note Sequence")
                .compute("_compute_refund_sequence")
                .readonly(false)
                .store(true)
                .help(
                    "Check this box if you don't want to share the same sequence for invoices and credit notes made from this journal",
                ),
            FieldDef::boolean("payment_sequence")
                .string("Dedicated Payment Sequence")
                .compute("_compute_payment_sequence")
                .readonly(false)
                .store(true)
                .precompute(true)
                .help(
                    "Check this box if you don't want to share the same sequence on payments and bank transactions posted on this journal",
                ),
            FieldDef::many2one("invoice_template_pdf_report_id", "ir.actions.report")
                .string("Invoice report")
                .domain("[('id', 'in', available_invoice_template_pdf_report_ids)]")
                .readonly(false),
            // computed one2many without an inverse (account_journal.py:186-189);
            // the port keeps the comodel and leaves the inverse empty.
            FieldDef::one2many(
                "available_invoice_template_pdf_report_ids",
                "ir.actions.report",
                "",
            )
            .compute("_compute_available_invoice_template_pdf_report_ids"),
            FieldDef::boolean("display_invoice_template_pdf_report_id")
                .compute("_compute_display_invoice_template_pdf_report_id"),
            FieldDef::text("sequence_override_regex")
                .help(
                    "Technical field used to enforce complex sequence composition that the system would normally misunderstand.\nThis is a regex that can include all the following capture groups: prefix1, year, prefix2, month, prefix3, seq, suffix.\nThe prefix* groups are the separators between the year, month and the actual increasing sequence number (seq).\ne.g: ^(?P<prefix1>.*?)(?P<year>\\d{4})(?P<prefix2>\\D*?)(?P<month>\\d{2})(?P<prefix3>\\D+?)(?P<seq>\\d+)(?P<suffix>\\D*?)$",
                ),
            FieldDef::one2many("inbound_payment_method_line_ids", "account.payment.method.line", "journal_id")
                .domain(v!([v!(["payment_type", "=", "inbound"])]))
                .compute("_compute_inbound_payment_method_line_ids")
                .store(true)
                .readonly(false)
                .string("Inbound Payment Methods")
                .copy(false)
                .check_company(true)
                .help(
                    "Manual: Get paid by any method outside of Odoo.\nPayment Providers: Each payment provider has its own Payment Method. Request a transaction on/to a card thanks to a payment token saved by the partner when buying or subscribing online.\nBatch Deposit: Collect several customer checks at once generating and submitting a batch deposit to your bank. Module account_batch_payment is necessary.\nSEPA Direct Debit: Get paid in the SEPA zone thanks to a mandate your partner will have granted to you. Module account_sepa is necessary.\n",
                ),
            FieldDef::one2many("outbound_payment_method_line_ids", "account.payment.method.line", "journal_id")
                .domain(v!([v!(["payment_type", "=", "outbound"])]))
                .compute("_compute_outbound_payment_method_line_ids")
                .store(true)
                .readonly(false)
                .string("Outbound Payment Methods")
                .copy(false)
                .check_company(true)
                .help(
                    "Manual: Pay by any method outside of Odoo.\nCheck: Pay bills by check and print it from Odoo.\nSEPA Credit Transfer: Pay in the SEPA zone by submitting a SEPA Credit Transfer file to your bank. Module account_sepa is necessary.\n",
                ),
            FieldDef::many2one("profit_account_id", "account.account")
                .check_company(true)
                .index(IndexSpec::BTreeNotNull)
                .help(
                    "Used to register a profit when the ending balance of a cash register differs from what the system computes",
                )
                .string("Profit Account")
                .domain("[('account_type', 'in', ('income', 'income_other'))]"),
            FieldDef::boolean("profit_account_active")
                .related("profit_account_id.active")
                .string("Profit Account Active"),
            FieldDef::many2one("loss_account_id", "account.account")
                .check_company(true)
                .index(IndexSpec::BTreeNotNull)
                .help(
                    "Used to register a loss when the ending balance of a cash register differs from what the system computes",
                )
                .string("Loss Account")
                .domain("[('account_type', '=', 'expense')]"),
            FieldDef::boolean("loss_account_active")
                .related("loss_account_id.active")
                .string("Loss Account Active"),
            // Bank journals fields
            FieldDef::many2one("company_partner_id", "res.partner")
                .related("company_id.partner_id")
                .string("Account Holder")
                .readonly(true)
                .store(false),
            FieldDef::many2one("bank_account_id", "res.partner.bank")
                .string("Bank Account")
                .ondelete("restrict")
                .copy(false)
                .index(IndexSpec::BTreeNotNull)
                .check_company(true)
                .domain("[('partner_id','=', company_partner_id)]"),
            FieldDef::selection(
                "bank_statements_source",
                SelectionSpec::Method("_get_bank_statements_available_sources"),
            )
            .string("Bank Feeds")
            .default(v!("undefined"))
            .help("Defines how the bank statements will be registered"),
            FieldDef::char("bank_name")
                .related("bank_account_id.bank_name")
                .readonly(false),
            FieldDef::char("bank_account_number")
                .related("bank_account_id.account_number")
                .readonly(false),
            FieldDef::char("bank_bic")
                .related("bank_account_id.bank_bic")
                .readonly(false),
            // alias configuration for journals
            FieldDef::char("alias_name")
                .help(
                    "Send one separate email for each invoice.\nAny file extension will be accepted.\nOnly PDF and XML files will be interpreted by Odoo",
                ),
            FieldDef::many2one("journal_group_id", "account.journal.group")
                .string("Ledger")
                .index(IndexSpec::BTreeNotNull)
                .help(
                    "By default, all journals post to the Statutory Ledger (Local GAAP). \nSpecifying a ledger allows you to isolate IFRS, Tax, or Intercompany adjustments without affecting local statutory accounts.",
                ),
            // computed many2many without a relation (account_journal.py:265-268)
            FieldDef::many2many("available_payment_method_ids", "account.payment.method", "", "", "")
                .compute("_compute_available_payment_method_ids"),
            // used to hide or show payment method options if needed
            FieldDef::char("selected_payment_method_codes")
                .compute("_compute_selected_payment_method_codes"),
            FieldDef::date("accounting_date").compute("_compute_accounting_date"),
            FieldDef::boolean("display_alias_fields").compute("_compute_display_alias_fields"),
            FieldDef::boolean("has_invalid_statements").compute("_compute_has_invalid_statements"),
            FieldDef::boolean("show_fetch_in_einvoices_button")
                .string("Show E-Invoice Buttons")
                .compute("_compute_show_fetch_in_einvoices_button"),
            FieldDef::boolean("show_refresh_out_einvoices_status_button")
                .string("Show E-Invoice Status Buttons")
                .compute("_compute_show_refresh_out_einvoices_status_button"),
            FieldDef::char("incoming_einvoice_notification_email") // no longer incoming-specific, rename in master
                .string("Send Copy To")
                .help(
                    "Email addresses that should receive invoices copy/return reminders. Separate entries with ';'.",
                ),
            FieldDef::boolean("has_ledger").related("company_id.has_ledger"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_inbound_payment_methods", defaults::_default_inbound_payment_methods),
            Method::new("_default_outbound_payment_methods", defaults::_default_outbound_payment_methods),
            Method::new("_get_bank_statements_available_sources", defaults::_get_bank_statements_available_sources),
            Method::new("_default_invoice_reference_model", defaults::_default_invoice_reference_model).model(),
            Method::new("_get_default_account_domain", defaults::_get_default_account_domain).model(),
            // `default=lambda self: self.env.company` of `company_id`
            Method::new("_default_company_id", defaults::_default_company_id).model(),
            // `_check_company_domain = models.check_company_domain_parent_of`
            // (account_journal.py:48): the class attribute assignment makes
            // `check_company_domain_parent_of` the model's company domain.
            Method::new("_check_company_domain", crud::_check_company_domain),
            Method::new("_compute_has_invalid_statements", compute::_compute_has_invalid_statements),
            Method::new("_compute_display_alias_fields", compute::_compute_display_alias_fields),
            Method::new("_compute_code", compute::_compute_code).depends(&["type", "company_id"]),
            Method::new("_get_journals_payment_method_information", payment_information::_get_journals_payment_method_information),
            Method::new(
                "_compute_available_payment_method_ids",
                payment_information::_compute_available_payment_method_ids,
            )
            .depends(&["outbound_payment_method_line_ids", "inbound_payment_method_line_ids"]),
            Method::new("_compute_default_account_type", compute::_compute_default_account_type).depends(&["type"]),
            Method::new("_compute_inbound_payment_method_line_ids", compute::_compute_inbound_payment_method_line_ids)
                .depends(&["type", "currency_id"]),
            Method::new("_compute_outbound_payment_method_line_ids", compute::_compute_outbound_payment_method_line_ids)
                .depends(&["type", "currency_id"]),
            Method::new(
                "_compute_selected_payment_method_codes",
                compute::_compute_selected_payment_method_codes,
            )
            .depends(&["outbound_payment_method_line_ids", "inbound_payment_method_line_ids"]),
            Method::new("_compute_suspense_account_id", compute::_compute_suspense_account_id)
                .depends(&["company_id", "type"]),
            Method::new("_compute_accounting_date", compute::_compute_accounting_date)
                .depends(&["company_id"])
                .depends_context(&["move_date", "has_tax"]),
            Method::new("_compute_show_fetch_in_einvoices_button", compute::_compute_show_fetch_in_einvoices_button)
                .depends(&["type"]),
            Method::new(
                "_compute_show_refresh_out_einvoices_status_button",
                compute::_compute_show_refresh_out_einvoices_status_button,
            )
            .depends(&["type"]),
            Method::new("_onchange_type", compute::_onchange_type).onchange(&["type"]),
            Method::new("_compute_name_placeholder", compute::_compute_name_placeholder).depends(&["type"]),
            Method::new("_check_bank_account", checks::_check_bank_account).constrains(&["type", "bank_account_id"]),
            Method::new("_check_company_consistency", checks::_check_company_consistency).constrains(&["company_id"]),
            Method::new(
                "_check_type_default_account_id_type",
                checks::_check_type_default_account_id_type,
            )
            .constrains(&["type", "default_account_id"]),
            Method::new(
                "_check_payment_method_line_ids_multiplicity",
                payment_information::_check_payment_method_line_ids_multiplicity,
            )
            .constrains(&["inbound_payment_method_line_ids", "outbound_payment_method_line_ids"]),
            Method::new("_check_auto_post_draft_entries", checks::_check_auto_post_draft_entries).constrains(&["active"]),
            Method::new(
                "_check_incoming_einvoice_notification_email",
                checks::_check_incoming_einvoice_notification_email,
            )
            .constrains(&["type", "incoming_einvoice_notification_email"]),
            Method::new(
                "_onchange_incoming_einvoice_notification_email",
                compute::_onchange_incoming_einvoice_notification_email,
            )
            .onchange(&["incoming_einvoice_notification_email"]),
            Method::new("_compute_refund_sequence", compute::_compute_refund_sequence).depends(&["type"]),
            Method::new("_compute_payment_sequence", compute::_compute_payment_sequence).depends(&["type"]),
            Method::new(
                "_compute_available_invoice_template_pdf_report_ids",
                compute::_compute_available_invoice_template_pdf_report_ids,
            ),
            Method::new(
                "_compute_display_invoice_template_pdf_report_id",
                compute::_compute_display_invoice_template_pdf_report_id,
            ),
            Method::new("unlink", crud::unlink),
            Method::new("copy_data", crud::copy_data),
            Method::new("write", crud::write),
            Method::new("_alias_get_creation_values", crud::_alias_get_creation_values),
            Method::new("_alias_prepare_alias_name", crud::_alias_prepare_alias_name).model(),
            Method::new("_ensure_unique_alias", crud::_ensure_unique_alias).model(),
            Method::new("_get_next_journal_default_code", crud::_get_next_journal_default_code).model(),
            Method::new("_prepare_liquidity_account_vals", crud::_prepare_liquidity_account_vals).model(),
            Method::new("_prepare_credit_account_vals", crud::_prepare_credit_account_vals).model(),
            Method::new("_create_default_account", crud::_create_default_account).model(),
            Method::new("_fill_missing_values", crud::_fill_missing_values).model(),
            Method::new("create", crud::create).create_multi(),
            Method::new("set_bank_account", crud::set_bank_account),
            Method::new(
                "_assign_outstanding_account_to_payment_method_lines",
                payment_information::_assign_outstanding_account_to_payment_method_lines,
            ),
            Method::new("_compute_display_name", compute::_compute_display_name).depends(&["currency_id"]),
            Method::new("action_configure_bank_journal", methods::action_configure_bank_journal),
            Method::new("_create_document_from_attachment", methods::_create_document_from_attachment),
            Method::new("create_document_from_attachment", methods::create_document_from_attachment),
            Method::new("_get_journal_bank_account_balance", methods::_get_journal_bank_account_balance),
            Method::new(
                "_get_journal_inbound_outstanding_payment_accounts",
                methods::_get_journal_inbound_outstanding_payment_accounts,
            ),
            Method::new(
                "_get_journal_outbound_outstanding_payment_accounts",
                methods::_get_journal_outbound_outstanding_payment_accounts,
            ),
            Method::new("_get_available_payment_method_lines", payment_information::_get_available_payment_method_lines),
            Method::new("_is_payment_method_available", payment_information::_is_payment_method_available),
            Method::new("_process_reference_for_sale_order", methods::_process_reference_for_sale_order),
            Method::new(
                "_get_journal_notification_unsubscribe_scope",
                methods::_get_journal_notification_unsubscribe_scope,
            ),
            Method::new("_unsubscribe_invoice_notification_email", methods::_unsubscribe_invoice_notification_email),
            Method::new("_notify_einvoices_received", methods::_notify_einvoices_received),
            Method::new(
                "button_unsubscribe_from_invoice_notifications",
                methods::button_unsubscribe_from_invoice_notifications,
            ),
            Method::new("_notify_invoice_subscribers", methods::_notify_invoice_subscribers),
            Method::new("button_fetch_in_einvoices", methods::button_fetch_in_einvoices),
            Method::new("button_refresh_out_einvoices_status", methods::button_refresh_out_einvoices_status),
            Method::new("message_new", methods::message_new).model(),
        ]
    }
}

/// The static `(value, label)` pairs of a `Selection` field of this model
/// (`self._fields[...].selection`), for the methods that read them.
pub(crate) fn static_selection_of(field: &FieldDef) -> Vec<(String, String)> {
    match &field.args {
        FieldArgs::Selection {
            selection: Some(SelectionSpec::Static(pairs)),
            ..
        } => pairs.clone(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let journal = AccountJournal;
        assert_eq!(journal.module(), "account");
        let meta = journal.meta();
        assert_eq!(meta.name.as_deref(), Some("account.journal"));
        assert_eq!(meta.description.as_deref(), Some("Journal"));
        assert_eq!(meta.order.as_deref(), Some("sequence, type, code"));
        // _inherit (account_journal.py:42-46) with _name kept
        assert_eq!(
            meta.inherit,
            vec![
                "portal.mixin".to_string(),
                "mail.alias.mixin.optional".to_string(),
                "mail.thread".to_string(),
                "mail.activity.mixin".to_string(),
            ],
        );
        assert!(meta.check_company_auto.unwrap_or(false));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_code_company_uniq");
        assert_eq!(meta.sql_constraints[0].definition, "unique (company_id, code)");
    }

    #[test]
    fn test_fields_follow_the_python_order() {
        // the field order of account_journal.py:84-298
        let names: Vec<String> = AccountJournal.fields().iter().map(|f| f.name.clone()).collect();
        assert_eq!(
            names,
            vec![
                "name", "name_placeholder", "code", "active", "type", "is_self_billing",
                "default_account_type", "default_account_id", "default_account_active",
                "suspense_account_id", "suspense_account_active", "non_deductible_account_id",
                "non_deductible_account_active", "restrict_mode_hash_table", "sequence",
                "invoice_reference_type", "invoice_reference_model", "currency_id", "company_id",
                "country_code", "account_fiscal_country_group_codes", "refund_sequence",
                "payment_sequence", "invoice_template_pdf_report_id",
                "available_invoice_template_pdf_report_ids",
                "display_invoice_template_pdf_report_id", "sequence_override_regex",
                "inbound_payment_method_line_ids", "outbound_payment_method_line_ids",
                "profit_account_id", "profit_account_active", "loss_account_id",
                "loss_account_active", "company_partner_id", "bank_account_id",
                "bank_statements_source", "bank_name", "bank_account_number", "bank_bic",
                "alias_name", "journal_group_id", "available_payment_method_ids",
                "selected_payment_method_codes", "accounting_date", "display_alias_fields",
                "has_invalid_statements", "show_fetch_in_einvoices_button",
                "show_refresh_out_einvoices_status_button",
                "incoming_einvoice_notification_email", "has_ledger",
            ],
        );
    }

    #[test]
    fn test_methods_are_all_registered() {
        // every method def of the Python file (account_journal.py:51-1424)
        let names: Vec<&str> = AccountJournal.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_default_inbound_payment_methods", "_default_outbound_payment_methods",
                "_get_bank_statements_available_sources", "_default_invoice_reference_model",
                "_get_default_account_domain", "_default_company_id",
                // the `_check_company_domain = models.check_company_domain_parent_of`
                // class attribute (account_journal.py:48)
                "_check_company_domain",
                "_compute_has_invalid_statements", "_compute_display_alias_fields",
                "_compute_code", "_get_journals_payment_method_information",
                "_compute_available_payment_method_ids", "_compute_default_account_type",
                "_compute_inbound_payment_method_line_ids",
                "_compute_outbound_payment_method_line_ids",
                "_compute_selected_payment_method_codes", "_compute_suspense_account_id",
                "_compute_accounting_date", "_compute_show_fetch_in_einvoices_button",
                "_compute_show_refresh_out_einvoices_status_button", "_onchange_type",
                "_compute_name_placeholder", "_check_bank_account",
                "_check_company_consistency", "_check_type_default_account_id_type",
                "_check_payment_method_line_ids_multiplicity", "_check_auto_post_draft_entries",
                "_check_incoming_einvoice_notification_email",
                "_onchange_incoming_einvoice_notification_email", "_compute_refund_sequence",
                "_compute_payment_sequence", "_compute_available_invoice_template_pdf_report_ids",
                "_compute_display_invoice_template_pdf_report_id", "unlink", "copy_data",
                "write", "_alias_get_creation_values", "_alias_prepare_alias_name",
                "_ensure_unique_alias", "_get_next_journal_default_code",
                "_prepare_liquidity_account_vals", "_prepare_credit_account_vals",
                "_create_default_account", "_fill_missing_values", "create",
                "set_bank_account", "_assign_outstanding_account_to_payment_method_lines",
                "_compute_display_name", "action_configure_bank_journal",
                "_create_document_from_attachment", "create_document_from_attachment",
                "_get_journal_bank_account_balance",
                "_get_journal_inbound_outstanding_payment_accounts",
                "_get_journal_outbound_outstanding_payment_accounts",
                "_get_available_payment_method_lines", "_is_payment_method_available",
                "_process_reference_for_sale_order",
                "_get_journal_notification_unsubscribe_scope",
                "_unsubscribe_invoice_notification_email", "_notify_einvoices_received",
                "button_unsubscribe_from_invoice_notifications", "_notify_invoice_subscribers",
                "button_fetch_in_einvoices", "button_refresh_out_einvoices_status",
                "message_new",
            ],
        );
    }
}
