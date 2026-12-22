//! The `ModelDef` of `AccountMove`
//! (`odoo/addons/account/models/account_move.py:81`, `account.move`): the
//! meta attributes, every field (Python lines 118-841) and the registration
//! of the methods whose `def` lies in lines 81-1581. The method bodies live
//! in the sibling submodules.
//!
//! Python class attributes with no `ModelMeta` equivalent yet (kept here for
//! the integrator): `_mail_post_access = 'read'`, `_sequence_index =
//! "journal_id"` and `_mailing_enabled = True` (mail / sequence mixin class
//! attributes). `_explanation`, `_rec_names_search` and the class-level
//! `models.Index` objects are declared on the meta, and the `tracking=True`
//! of the fifteen tracked fields on the fields, since 2026-12-22.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields::{IndexSpec, MethodSpec, SelectionSpec};
use odoo_orm::prelude::*;
use odoo_orm::table_objects::TableObject;

use super::compute_amounts;
use super::compute_invoice;
use super::compute_sequence;
use super::compute_widgets;
use super::sql_computes;
use super::{CLASS_INDEXES, PAYMENT_STATE_SELECTION, REVIEW_STATE_SELECTION, UNIQUE_NAME_INDEX_MESSAGE};

/// `[(value, label), ...]` as the static selection of a field.
fn selection(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(
        pairs
            .iter()
            .map(|(value, label)| (value.to_string(), label.to_string()))
            .collect(),
    )
}

/// `class AccountMove(models.Model)` (account_move.py:81): the core model for
/// financial accounting (journal entries, invoices, bills).
pub struct AccountMove;

impl ModelDef for AccountMove {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'account.move'`,
        // `_inherit = ['portal.mixin', 'mail.thread.main.attachment',
        //              'mail.activity.mixin', 'sequence.mixin',
        //              'product.catalog.mixin', 'account.document.import.mixin']`
        // — the `_name` is kept (the redefinition case of contract §4).
        let meta = ModelMeta {
            inherit: vec![
                "portal.mixin".into(),
                "mail.thread.main.attachment".into(),
                "mail.activity.mixin".into(),
                "sequence.mixin".into(),
                "product.catalog.mixin".into(),
                "account.document.import.mixin".into(),
            ],
            ..ModelMeta::new("account.move")
                .description("Journal Entry")
                // `_explanation` (account_move.py:83)
                .explanation(
                    "The core model for financial accounting (journal entries, invoices, bills). Each record represents a transaction between the company and another party, or internal financial adjustments.",
                )
                .order("date desc, name desc, invoice_date desc, id desc")
                // `_rec_names_search = ('name', 'partner_id.name', 'ref')` (account_move.py:90)
                .rec_names_search(&["name", "partner_id.name", "ref"])
                // `_check_company_auto = True` (account_move.py:88)
                .check_company_auto(true)
                // `_check_document_tax_mode_set = models.Constraint(...)`
                // (account_move.py:838-841)
                .sql_constraint(SqlConstraint::new(
                    "_check_document_tax_mode_set",
                    "check(move_type NOT IN ('out_invoice', 'out_refund', 'out_receipt', 'in_invoice', 'in_refund', 'in_receipt') OR document_tax_mode IS NOT NULL)",
                    "The document tax mode must be set.",
                ))
        };
        // the class-level `models.Index` / `models.UniqueIndex` attributes
        // (account_move.py:824-836), in file order; the name of the SQL object
        // is the class attribute without its leading underscore
        // (`TableObject.__set_name__`, table_objects.py:47)
        CLASS_INDEXES.iter().fold(meta, |meta, (name, definition, unique)| {
            let name = name.trim_start_matches('_');
            if *unique {
                meta.index(TableObject::unique_index(name, *definition, UNIQUE_NAME_INDEX_MESSAGE))
            } else {
                meta.index(TableObject::index(name, *definition))
            }
        })
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // === Accounting fields === (account_move.py:117)
            FieldDef::char("name")
                .string("Number")
                .compute("_compute_name")
                .inverse("_inverse_name")
                .readonly(false)
                .store(true)
                .copy(false)
                .index(IndexSpec::Trigram)
                .tracking(true), // `tracking=True` (account_move.py:122)
            FieldDef::char("name_placeholder").compute("_compute_name_placeholder"),
            FieldDef::char("ref")
                .string("Reference")
                .copy(false)
                .index(IndexSpec::Trigram)
                .tracking(true), // `tracking=True` (account_move.py:129)
            FieldDef::date("date")
                .string("Date")
                .index(true)
                .compute("_compute_date")
                .store(true)
                .required(true)
                .readonly(false)
                .precompute(true)
                .copy(false)
                .tracking(true), // `tracking=True` (account_move.py:137)
            FieldDef::selection(
                "state",
                selection(&[("draft", "Draft"), ("posted", "Posted"), ("cancel", "Cancelled")]),
            )
            .string("Status")
            .required(true)
            .readonly(true)
            .copy(false)
            .default(v!("draft"))
            .tracking(true), // `tracking=True` (account_move.py:149)
            FieldDef::selection(
                "move_type",
                selection(&[
                    ("entry", "Journal Entry"),
                    ("out_invoice", "Customer Invoice"),
                    ("out_refund", "Customer Credit Note"),
                    ("in_invoice", "Vendor Bill"),
                    ("in_refund", "Vendor Credit Note"),
                    ("out_receipt", "Sales Receipt"),
                    ("in_receipt", "Purchase Receipt"),
                ]),
            )
            .string("Type")
            .required(true)
            .index(true)
            .default(v!("entry"))
            .tracking(true), // `tracking=True` (account_move.py:164)
            FieldDef::boolean("is_storno").compute("_compute_is_storno"),
            FieldDef::many2one("journal_id", "account.journal")
                .string("Journal")
                .compute("_compute_journal_id")
                .inverse("_inverse_journal_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .required(true)
                .check_company(true)
                .domain("[('id', 'in', suitable_journal_ids)]"),
            FieldDef::many2one("journal_group_id", "account.journal.group")
                .related("journal_id.journal_group_id")
                .string("Ledger")
                .store(false),
            FieldDef::many2one("journal_company_id", "res.company")
                .related("journal_id.company_id")
                .string("Company of the Journal"),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .compute("_compute_company_id")
                .inverse("_inverse_company_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .index(true),
            FieldDef::one2many("line_ids", "account.move.line", "move_id")
                .string("Journal Items")
                .copy(true),
            // === Link to the partial that created this exchange move === (account_move.py:202)
            FieldDef::one2many("exchange_diff_partial_ids", "account.partial.reconcile", "exchange_move_id")
                .string("Related reconciliation"),
            // === Payment fields === (account_move.py:209)
            FieldDef::many2one("origin_payment_id", "account.payment") // the payment this is the journal entry of
                .string("Payment")
                .index(IndexSpec::BTreeNotNull)
                .copy(false)
                .check_company(true),
            FieldDef::many2many(
                "matched_payment_ids", // the payments linked to this invoice
                "account.payment",
                "account_move__account_payment",
                "invoice_id",
                "payment_id",
            )
            .string("Matched Payments")
            .copy(false),
            FieldDef::many2many(
                "reconciled_payment_ids",
                "account.payment",
                // Python leaves the relation implicit; the setup computes
                // '%s_%s_rel' of the sorted table names
                "account_move_account_payment_rel",
                "account_move",
                "account_payment",
            )
            .string("Reconciled Payments")
            .compute("_compute_reconciled_payment_ids")
            .search("_search_reconciled_payment_ids")
            .help("Payments that have been reconciled with this invoice."),
            FieldDef::integer("payment_count").compute("_compute_payment_count").compute_sudo(true),
            // === Statement fields === (account_move.py:232)
            FieldDef::many2one("statement_line_id", "account.bank.statement.line")
                .string("Bank Transaction")
                .copy(false)
                .check_company(true)
                .index(IndexSpec::BTreeNotNull),
            FieldDef::many2one("statement_id", "account.bank.statement")
                .related("statement_line_id.statement_id"),
            // === Adjusting Entries fields === (account_move.py:244)
            FieldDef::many2many(
                "adjusting_entry_origin_move_ids",
                "account.move",
                "adjusting_entries__account_move",
                "move_id",
                "adjusting_entry_move_id",
            )
            .string("Adjusting Entry Origin Moves"),
            FieldDef::char("adjusting_entry_origin_label").compute("_compute_adjusting_entry_origin_label"),
            FieldDef::integer("adjusting_entry_origin_moves_count")
                .string("Adjusting Entry Origin Moves Count")
                .compute("_compute_adjusting_entry_origin_moves_count"),
            FieldDef::many2many(
                "adjusting_entries_move_ids",
                "account.move",
                "adjusting_entries__account_move",
                "adjusting_entry_move_id",
                "move_id",
            )
            .string("Created Adjusting Entries"),
            FieldDef::integer("adjusting_entries_count")
                .string("Adjusting Entries Count")
                .compute("_compute_adjusting_entries_count"),
            // === Cash basis feature fields === (account_move.py:269)
            // used to keep track of the tax cash basis reconciliation. This is needed
            // when cancelling the source: it will post the inverse journal entry to
            // cancel that part too.
            FieldDef::many2one("tax_cash_basis_rec_id", "account.partial.reconcile")
                .index(IndexSpec::BTreeNotNull)
                .string("Tax Cash Basis Entry of"),
            FieldDef::many2one("tax_cash_basis_origin_move_id", "account.move")
                .index(IndexSpec::BTreeNotNull)
                .string("Cash Basis Origin")
                .readonly(true)
                .help("The journal entry from which this tax cash basis journal entry has been created."),
            FieldDef::one2many(
                "tax_cash_basis_created_move_ids",
                "account.move",
                "tax_cash_basis_origin_move_id",
            )
            .string("Cash Basis Entries")
            .help("The cash basis entries created from the taxes on this entry, when reconciling its lines."),
            // used by cash basis taxes, telling the lines of the move are always
            // exigible. This happens if the move contains no payable or receivable line.
            FieldDef::boolean("always_tax_exigible")
                .compute("_compute_always_tax_exigible")
                .store(true)
                .readonly(false),
            // === Misc fields === (account_move.py:296)
            FieldDef::selection(
                "auto_post",
                selection(&[
                    ("no", "No"),
                    ("at_date", "At Date"),
                    ("monthly", "Monthly"),
                    ("quarterly", "Quarterly"),
                    ("yearly", "Yearly"),
                ]),
            )
            .string("Auto-post")
            .default(v!("no"))
            .required(true)
            .copy(false)
            .help("Specify whether this entry is posted automatically on its accounting date, and any similar recurring invoices."),
            FieldDef::date("auto_post_until")
                .string("Auto-post until")
                .copy(false)
                .compute("_compute_auto_post_until")
                .store(true)
                .readonly(false)
                .help("This recurring move will be posted up to and including this date."),
            FieldDef::many2one("auto_post_origin_id", "account.move")
                .string("First recurring entry")
                .readonly(true)
                .copy(false)
                .index(IndexSpec::BTreeNotNull),
            FieldDef::boolean("hide_post_button").compute("_compute_hide_post_button").readonly(true),
            FieldDef::selection(
                "review_state",
                {
                    // `('no_review', "No Review") + REVIEW_STATE_SELECTION`
                    let mut pairs: Vec<(String, String)> =
                        vec![("no_review".to_string(), "No Review".to_string())];
                    pairs.extend(
                        REVIEW_STATE_SELECTION
                            .iter()
                            .map(|(value, label)| (value.to_string(), label.to_string())),
                    );
                    SelectionSpec::Static(pairs)
                },
            )
            .string("Review")
            .copy(false)
            .default(v!("no_review"))
            .required(true)
            .tracking(true), // `tracking=True` (account_move.py:326)
            FieldDef::boolean("posted_before").copy(false),
            FieldDef::boolean("inventory_closing").string("Inventory Closing").default(v!(false)),
            FieldDef::many2many("suitable_journal_ids", "account.journal", "", "", "")
                .compute("_compute_suitable_journal_ids"),
            FieldDef::char("highest_name").compute("_compute_highest_name"),
            FieldDef::boolean("made_sequence_gap"), // store whether this is the first move breaking the natural sequencing
            FieldDef::boolean("show_name_warning").store(false),
            FieldDef::char("type_name").string("Type Name").compute("_compute_type_name"),
            FieldDef::char("country_code")
                .related("company_id.account_fiscal_country_id.code")
                .readonly(true)
                .depends(&["company_id"]),
            FieldDef::json("account_fiscal_country_group_codes")
                .related("company_id.account_fiscal_country_group_codes"),
            FieldDef::selection("company_price_include", selection(&[]))
                .related("company_id.account_price_include")
                .readonly(true), // the selection comes from the related field at setup
            FieldDef::one2many("attachment_ids", "ir.attachment", "res_id")
                .domain(v!([v!(["res_model", "=", "account.move"])]))
                .string("Attachments"),
            FieldDef::one2many("audit_trail_message_ids", "mail.message", "res_id")
                .domain(v!([
                    v!(["model", "=", "account.move"]),
                    v!(["message_type", "=", "notification"]),
                ]))
                .string("Audit Trail Messages"),
            FieldDef::boolean("no_followup")
                .string("No Reminder")
                .compute("_compute_no_followup")
                .inverse("_inverse_no_followup")
                .readonly(false)
                .help("Exclude this journal entry from Reminder reports."),
            FieldDef::boolean("company_vat_disabled").related("company_id.vat_disabled"),
            // === Hash Fields === (account_move.py:361)
            FieldDef::boolean("restrict_mode_hash_table").related("journal_id.restrict_mode_hash_table"),
            FieldDef::integer("secure_sequence_number")
                .string("Inalterability No Gap Sequence #")
                .readonly(true)
                .copy(false)
                .index(true),
            FieldDef::char("inalterable_hash")
                .string("Inalterability Hash")
                .readonly(true)
                .copy(false)
                .index(IndexSpec::BTreeNotNull),
            FieldDef::boolean("secured")
                .compute("_compute_secured")
                .search("_search_secured")
                .help("The entry is secured with an inalterable hash."),
            // ==============================================================================================
            //                                          INVOICE
            // ==============================================================================================
            // /!\ invoice_line_ids is just a subset of line_ids. (account_move.py:375)
            FieldDef::one2many("invoice_line_ids", "account.move.line", "move_id")
                .string("Invoice lines")
                .copy(false)
                .domain(v!([v!(["display_type", "in", ("product", "line_section", "line_subsection", "line_note")])])),
            // === Date fields === (account_move.py:383)
            FieldDef::date("invoice_date").string("Invoice/Bill Date").index(true).copy(false),
            FieldDef::date("invoice_date_due")
                .string("Due Date")
                .compute("_compute_invoice_date_due")
                .store(true)
                .readonly(false)
                .index(true)
                .copy(false),
            FieldDef::date("delivery_date")
                .string("Delivery Date")
                .copy(false)
                .store(true)
                .compute("_compute_delivery_date")
                .inverse("_inverse_delivery_date")
                .precompute(true)
                .readonly(false),
            FieldDef::boolean("show_delivery_date").compute("_compute_show_delivery_date"),
            FieldDef::date("taxable_supply_date")
                .string("Taxable Supply Date")
                .copy(false)
                .store(true)
                .compute("_compute_taxable_supply_date")
                .precompute(true)
                .readonly(false),
            FieldDef::boolean("show_taxable_supply_date").compute("_compute_show_taxable_supply_date"),
            FieldDef::char("taxable_supply_date_placeholder")
                .compute("_compute_taxable_supply_date_placeholder"),
            FieldDef::many2one("invoice_payment_term_id", "account.payment.term")
                .string("Payment Terms")
                .compute("_compute_invoice_payment_term_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .inverse("_inverse_invoice_payment_term_id")
                .check_company(true),
            FieldDef::json("needed_terms").compute("_compute_needed_terms").exportable(false),
            FieldDef::boolean("needed_terms_dirty").compute("_compute_needed_terms"),
            FieldDef::selection("tax_calculation_rounding_method", selection(&[]))
                .related("company_id.tax_calculation_rounding_method")
                .string("Tax calculation rounding method")
                .readonly(true), // the selection comes from the related field at setup
            FieldDef::boolean("show_journal").compute("_compute_show_journal"),
            // === Partner fields === (account_move.py:428)
            FieldDef::many2one("partner_id", "res.partner")
                .string("Partner")
                .readonly(false)
                .inverse("_inverse_partner_id")
                .check_company(true)
                .index(true)
                .ondelete("restrict")
                .tracking(true), // `tracking=True` (account_move.py:433)
            FieldDef::many2one("commercial_partner_id", "res.partner")
                .string("Commercial Entity")
                .compute("_compute_commercial_partner_id")
                .store(true)
                .readonly(true)
                .index(true)
                .ondelete("restrict")
                .check_company(true),
            FieldDef::many2one("partner_shipping_id", "res.partner")
                .string("Delivery Address")
                .compute("_compute_partner_shipping_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .check_company(true)
                .help("The delivery address will be used in the computation of the fiscal position."),
            FieldDef::many2one("partner_bank_id", "res.partner.bank")
                .string("Recipient Bank")
                .compute("_compute_partner_bank_id")
                .store(true)
                .readonly(false)
                .help(
                    "Bank Account Number to which the invoice will be paid. \
                     A Company bank account if this is a Customer Invoice or Vendor Credit Note, \
                     otherwise a Partner bank account number.",
                )
                .check_company(true)
                .index(IndexSpec::BTreeNotNull)
                .ondelete("restrict")
                .tracking(true), // `tracking=True` (account_move.py:462)
            FieldDef::many2one("fiscal_position_id", "account.fiscal.position")
                .string("Fiscal Position")
                .check_company(true)
                .compute("_compute_fiscal_position_id")
                .store(true)
                .readonly(false)
                .index(true)
                .precompute(true)
                .ondelete("restrict")
                .help(
                    "Fiscal positions are used to adapt taxes and accounts for particular \
                     customers or sales orders/invoices. The default value comes from the customer.",
                ),
            // === Payment fields === (account_move.py:476)
            FieldDef::char("payment_reference")
                .string("Payment Reference")
                .index(IndexSpec::Trigram)
                .copy(false)
                .help("The payment reference to set on journal items.")
                .compute("_compute_payment_reference")
                .inverse("_inverse_payment_reference")
                .store(true)
                .readonly(false)
                .tracking(true), // `tracking=True` (account_move.py:482)
            FieldDef::char("sanitize_payment_reference")
                .string("Label sanitize")
                .compute("_compute_sanitize_payment_reference")
                .compute_sql("_compute_sql_sanitize_payment_reference")
                .compute_sudo(false),
            FieldDef::boolean("display_qr_code")
                .string("Display QR-code")
                .compute("_compute_display_qr_code"),
            FieldDef::boolean("display_link_qr_code")
                .string("Display Link QR-code")
                .compute("_compute_display_link_qr_code"),
            FieldDef::selection("qr_code_method", SelectionSpec::Method("_selection_qr_code_method"))
                .string("Payment QR-code")
                .copy(false)
                .compute("_compute_qr_code_method")
                .store(true)
                .readonly(false)
                .help(
                    "Type of QR-code to be generated for the payment of this invoice, \
                     when printing it. If left blank, the first available and usable method \
                     will be used.",
                ),
            // === Payment widget fields === (account_move.py:510)
            FieldDef::json("invoice_outstanding_credits_debits_widget")
                .groups("account.group_account_invoice,account.group_account_readonly")
                .compute("_compute_payments_widget_to_reconcile_info")
                .exportable(false),
            FieldDef::boolean("invoice_has_outstanding")
                .groups("account.group_account_invoice,account.group_account_readonly")
                .compute("_compute_invoice_has_outstanding"),
            FieldDef::json("invoice_payments_widget")
                .groups("account.group_account_invoice,account.group_account_readonly")
                .compute("_compute_payments_widget_reconciled_info")
                .exportable(false),
            FieldDef::many2one("preferred_payment_method_line_id", "account.payment.method.line")
                .string("Preferred Payment Method Line")
                .compute("_compute_preferred_payment_method_line_id")
                .store(true)
                .readonly(false),
            // === Currency fields === (account_move.py:534)
            FieldDef::many2one("company_currency_id", "res.currency")
                .string("Company Currency")
                .related("company_id.currency_id")
                .readonly(true),
            FieldDef::many2one("currency_id", "res.currency")
                .string("Currency")
                .required(true)
                .compute("_compute_currency_id")
                .inverse("_inverse_currency_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .tracking(true), // `tracking=True` (account_move.py:542)
            FieldDef::float("expected_currency_rate")
                .compute("_compute_expected_currency_rate")
                .digits(false), // digits=0: NUMERIC without fixed precision
            FieldDef::float("invoice_currency_rate")
                .string("Currency Rate")
                .compute("_compute_invoice_currency_rate")
                .store(true)
                .precompute(true)
                .readonly(false)
                .copy(false)
                .digits(false) // digits=0
                .help("Currency rate from company currency to document currency."),
            // === Amount fields === (account_move.py:559)
            FieldDef::integer("direction_sign")
                .compute("_compute_direction_sign")
                .help("Multiplicator depending on the document type, to convert a price into a balance"),
            FieldDef::monetary("amount_untaxed", "currency_id")
                .string("Untaxed Amount")
                .compute("_compute_amount")
                .store(true)
                .readonly(true)
                .tracking(true), // `tracking=True` (account_move.py:567)
            FieldDef::monetary("amount_tax", "currency_id")
                .string("Tax")
                .compute("_compute_amount")
                .store(true)
                .readonly(true),
            FieldDef::monetary("amount_total", "currency_id")
                .string("Total")
                .compute("_compute_amount")
                .store(true)
                .readonly(true)
                .inverse("_inverse_amount_total"),
            FieldDef::monetary("amount_residual", "currency_id")
                .string("Amount Due")
                .compute("_compute_amount")
                .store(true),
            FieldDef::monetary("amount_untaxed_signed", "company_currency_id")
                .string("Untaxed Amount Signed")
                .compute("_compute_amount")
                .store(true)
                .readonly(true),
            FieldDef::monetary("amount_untaxed_in_currency_signed", "currency_id")
                .string("Untaxed Amount Signed Currency")
                .compute("_compute_amount")
                .store(true)
                .readonly(true),
            FieldDef::monetary("amount_tax_signed", "company_currency_id")
                .string("Tax Signed")
                .compute("_compute_amount")
                .store(true)
                .readonly(true),
            FieldDef::monetary("amount_total_signed", "company_currency_id")
                .string("Total Signed")
                .compute("_compute_amount")
                .store(true)
                .readonly(true),
            FieldDef::monetary("amount_total_in_currency_signed", "currency_id")
                .string("Total in Currency Signed")
                .compute("_compute_amount")
                .store(true)
                .readonly(true),
            FieldDef::monetary("amount_residual_signed", "company_currency_id")
                .string("Amount Due Signed")
                .compute("_compute_amount")
                .store(true),
            FieldDef::json("tax_totals")
                .string("Invoice Totals")
                .compute("_compute_tax_totals")
                .inverse("_inverse_tax_totals")
                .help("Edit Tax amounts if you encounter rounding issues.")
                .exportable(false),
            FieldDef::selection(
                "payment_state",
                selection(&PAYMENT_STATE_SELECTION),
            )
            .string("Payment Status")
            .compute("_compute_payment_state")
            .store(true)
            .readonly(true)
            .copy(false)
            .tracking(true), // `tracking=True` (account_move.py:624)
            FieldDef::selection(
                "status_in_payment",
                {
                    // `PAYMENT_STATE_SELECTION + [('draft', ...), ('posted', ...),
                    //  ('sent', ...), ('cancel', ...)]`
                    let mut pairs: Vec<(String, String)> = PAYMENT_STATE_SELECTION
                        .iter()
                        .map(|(value, label)| (value.to_string(), label.to_string()))
                        .collect();
                    pairs.extend(
                        [
                            ("draft", "Draft"),
                            ("posted", "Posted"),
                            ("sent", "Sent"),
                            ("cancel", "Cancelled"),
                        ]
                        .iter()
                        .map(|(value, label)| (value.to_string(), label.to_string())),
                    );
                    SelectionSpec::Static(pairs)
                },
            )
            .compute("_compute_status_in_payment")
            .compute_sql("_compute_sql_status_in_payment")
            .compute_sudo(false),
            FieldDef::char("amount_total_words")
                .string("Amount total in words")
                .compute("_compute_amount_total_words"),
            FieldDef::selection(
                "document_tax_mode",
                selection(&[("tax_excluded", "Tax Excl."), ("tax_included", "Tax Incl.")]),
            )
            .compute("_compute_document_tax_mode")
            .precompute(true)
            .store(true)
            .readonly(false),
            // === Reverse feature fields === (account_move.py:652)
            FieldDef::many2one("reversed_entry_id", "account.move")
                .string("Reversal of")
                .index(IndexSpec::BTreeNotNull)
                .readonly(true)
                .copy(false)
                .check_company(true),
            FieldDef::one2many("reversal_move_ids", "account.move", "reversed_entry_id"),
            FieldDef::integer("reversal_move_count").compute("_compute_reversal_move_count"),
            // === Vendor bill fields === (account_move.py:664)
            FieldDef::many2one("invoice_vendor_bill_id", "account.move")
                .store(false)
                .check_company(true)
                .help("Auto-complete from a previous bill or refund."),
            FieldDef::boolean("show_invoice_vendor_bill").compute("_compute_show_invoice_vendor_bill"),
            FieldDef::char("invoice_source_email").string("Source Email").tracking(true), // `tracking=True` (account_move.py:672)
            FieldDef::char("invoice_partner_display_name")
                .compute("_compute_invoice_partner_display_info")
                .store(true),
            FieldDef::boolean("is_manually_modified"),
            FieldDef::boolean("is_self_billing").related("journal_id.is_self_billing"),
            // === Fiduciary mode fields === (account_move.py:677)
            FieldDef::boolean("quick_edit_mode").compute("_compute_quick_edit_mode"),
            FieldDef::monetary("quick_edit_total_amount", "currency_id")
                .string("Total (Tax inc.)")
                .help(
                    "Use this field to encode the total amount of the invoice.\n\
                     Odoo will automatically create one invoice line with default values to match it.",
                ),
            FieldDef::json("quick_encoding_vals").compute("_compute_quick_encoding_vals").exportable(false),
            FieldDef::boolean("document_sequence_editable").related("company_id.document_sequence_editable"),
            FieldDef::boolean("set_to_review_documents").related("company_id.set_to_review_documents"),
            // === Misc Information === (account_move.py:688)
            FieldDef::html("narration")
                .string("Terms and Conditions")
                .compute("_compute_narration")
                .inverse("_inverse_narration")
                .store(true)
                .readonly(false),
            FieldDef::boolean("is_move_sent")
                .readonly(true)
                .copy(false)
                .help("It indicates that the invoice/payment has been sent or the PDF has been generated."),
            FieldDef::boolean("is_being_sent")
                .help("Is the move being sent asynchronously")
                .compute("_compute_is_being_sent"),
            FieldDef::selection(
                "move_sent_values",
                selection(&[("sent", "Sent"), ("not_sent", "Not Sent")]),
            )
            .string("Sent")
            .compute("_compute_move_sent_values")
            .compute_sql("_compute_sql_move_sent_values")
            .compute_sudo(false),
            FieldDef::many2one("invoice_user_id", "res.users")
                .string("Salesperson")
                .copy(false)
                .compute("_compute_invoice_default_sale_person")
                .store(true)
                .readonly(false)
                .tracking(true), // `tracking=True` (account_move.py:717)
            FieldDef::many2one("import_source_attachment_id", "ir.attachment")
                .index(IndexSpec::BTreeNotNull)
                .copy(false),
            // Technical field used to fit the generic behavior in mail templates.
            FieldDef::many2one("user_id", "res.users").string("User").related("invoice_user_id"),
            FieldDef::char("invoice_origin")
                .string("Origin")
                .readonly(true)
                .copy(false)
                .help("The document(s) that generated the invoice.")
                .tracking(true), // `tracking=True` (account_move.py:732)
            FieldDef::many2one("invoice_incoterm_id", "account.incoterms")
                .string("Incoterm")
                .compute("_compute_incoterm")
                .readonly(false)
                .store(true)
                .help(
                    "International Commercial Terms are a series of predefined commercial \
                     terms used in international transactions.",
                ),
            FieldDef::char("incoterm_location")
                .string("Incoterm Location")
                .compute("_compute_incoterm_location")
                .readonly(false)
                .store(true),
            FieldDef::many2one("invoice_cash_rounding_id", "account.cash.rounding")
                .string("Cash Rounding Method")
                .help("Defines the smallest coinage of the currency that can be used to pay by cash.")
                .compute("_compute_invoice_cash_rounding_id")
                .store(true)
                .readonly(false)
                .index(true),
            FieldDef::json("sending_data").copy(false),
            // `compute=lambda self:
            //      self._compute_linked_attachment_id('invoice_pdf_report_id',
            //                                         'invoice_pdf_report_file')`
            // (account_move.py:762) — the port carries the lambda as a field
            // closure with the same fixed arguments
            FieldDef::many2one("invoice_pdf_report_id", "ir.attachment")
                .string("PDF Attachment")
                .compute(MethodSpec::Closure(Arc::new(
                    |recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx| {
                        let args: Vec<Value> =
                            vec![v!("invoice_pdf_report_id"), v!("invoice_pdf_report_file")];
                        let kwargs = kwargs.clone();
                        Box::pin(async move {
                            recs.call("_compute_linked_attachment_id", &args, &kwargs).await
                        })
                    },
                )))
                .depends(&["invoice_pdf_report_file"]),
            FieldDef::binary("invoice_pdf_report_file")
                .attachment(true)
                .string("PDF File")
                .copy(false),
            FieldDef::char("invoice_incoterm_placeholder").compute("_compute_invoice_incoterm_placeholder"),
            // === Display purpose fields === (account_move.py:772)
            // used to have a dynamic domain on journal / taxes in the form view.
            FieldDef::char("invoice_filter_type_domain").compute("_compute_invoice_filter_type_domain"),
            FieldDef::many2one("bank_partner_id", "res.partner")
                .compute("_compute_bank_partner_id")
                .help("Technical field to get the domain on the bank"),
            // used to display a message when the invoice's accounting date is prior of the tax lock date
            FieldDef::char("tax_lock_date_message").compute("_compute_tax_lock_date_message"),
            // used for tracking the status of the currency
            FieldDef::boolean("display_inactive_currency_warning")
                .compute("_compute_display_inactive_currency_warning"),
            // used to filter the available taxes depending on the fiscal country and fiscal position.
            FieldDef::many2one("tax_country_id", "res.country").compute("_compute_tax_country_id"),
            FieldDef::char("tax_country_code").compute("_compute_tax_country_code"),
            FieldDef::boolean("has_reconciled_entries").compute("_compute_has_reconciled_entries"),
            FieldDef::boolean("show_reset_to_draft_button").compute("_compute_show_reset_to_draft_button"),
            FieldDef::text("partner_credit_warning")
                .compute("_compute_partner_credit_warning")
                .groups("account.group_account_invoice,account.group_account_readonly"),
            FieldDef::many2many("duplicated_ref_ids", "account.move", "", "", "")
                .compute("_compute_duplicated_ref_ids"),
            // used to check if any moves in duplicated_ref_ids are in the 'Draft' state.
            FieldDef::boolean("has_draft_move_duplicate").compute("_compute_duplicate_move_status"),
            FieldDef::boolean("is_exact_move_duplicate").compute("_compute_duplicate_move_status"),
            FieldDef::boolean("need_cancel_request").compute("_compute_need_cancel_request"),
            FieldDef::boolean("show_update_fpos")
                .string("Has Fiscal Position Changed")
                .store(false), // True if the fiscal position was changed
            // used to display the various dates and amount dues on the invoice's PDF
            FieldDef::json("payment_term_details")
                .compute("_compute_payment_term_details")
                .exportable(false),
            FieldDef::boolean("show_payment_term_details").compute("_compute_show_payment_term_details"),
            FieldDef::boolean("show_discount_details").compute("_compute_show_payment_term_details"),
            FieldDef::text("abnormal_amount_warning").compute("_compute_abnormal_warnings"),
            FieldDef::text("abnormal_date_warning").compute("_compute_abnormal_warnings"),
            FieldDef::json("alerts").compute("_compute_alerts"),
            FieldDef::html("taxes_legal_notes")
                .string("Taxes Legal Notes")
                .compute("_compute_taxes_legal_notes"),
            // payment_date is the minimum payment_date of the unpaid lines of the move.
            FieldDef::date("next_payment_date")
                .string("Next Payment Date")
                .compute("_compute_next_payment_date")
                .search("_search_next_payment_date"),
            FieldDef::boolean("display_send_button").compute("_compute_display_send_button"),
            FieldDef::boolean("highlight_send_button").compute("_compute_highlight_send_button"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // `_selection_qr_code_method` ports the `selection=lambda self: ...
            // env['res.partner.bank'].get_available_qr_methods_in_sequence()`
            // of the `qr_code_method` field (account_move.py:504)
            Method::new("_selection_qr_code_method", compute_sequence::_selection_qr_code_method),
            // the computes of lines 848-1053 (compute_sequence.rs)
            Method::new("_compute_qr_code_method", compute_sequence::_compute_qr_code_method)
                .depends(&["commercial_partner_id", "commercial_partner_id.qr_code_method"]),
            Method::new(
                "_compute_invoice_default_sale_person",
                compute_sequence::_compute_invoice_default_sale_person,
            )
            .depends(&["move_type", "partner_id"]),
            Method::new("_compute_is_being_sent", compute_sequence::_compute_is_being_sent)
                .depends(&["sending_data"]),
            Method::new("_compute_move_sent_values", compute_sequence::_compute_move_sent_values)
                .depends(&["is_move_sent"]),
            Method::new("_compute_sql_move_sent_values", sql_computes::_compute_sql_move_sent_values),
            Method::new("_compute_payment_reference", compute_sequence::_compute_payment_reference),
            Method::new(
                "_compute_sanitize_payment_reference",
                compute_sequence::_compute_sanitize_payment_reference,
            )
            .depends(&["payment_reference", "ref"]),
            Method::new(
                "_compute_sql_sanitize_payment_reference",
                sql_computes::_compute_sql_sanitize_payment_reference,
            ),
            Method::new("_get_accounting_date_source", compute_sequence::_get_accounting_date_source),
            Method::new("_compute_date", compute_sequence::_compute_date).depends(&[
                "invoice_date",
                "company_id",
                "move_type",
                "taxable_supply_date",
            ]),
            Method::new("_compute_auto_post_until", compute_sequence::_compute_auto_post_until)
                .depends(&["auto_post"]),
            Method::new("_compute_hide_post_button", compute_sequence::_compute_hide_post_button)
                .depends(&["date", "auto_post"]),
            Method::new("_compute_company_id", compute_sequence::_compute_company_id)
                .depends(&["journal_id"]),
            Method::new("_compute_journal_id", compute_sequence::_compute_journal_id).depends(&[
                "move_type",
                "origin_payment_id",
                "statement_line_id",
            ]),
            Method::new("_get_valid_journal_types", compute_sequence::_get_valid_journal_types),
            Method::new("_search_default_journal", compute_sequence::_search_default_journal),
            Method::new("_compute_is_storno", compute_sequence::_compute_is_storno)
                .depends(&["move_type"]),
            Method::new(
                "_compute_suitable_journal_ids",
                compute_sequence::_compute_suitable_journal_ids,
            )
            .depends(&["company_id", "invoice_filter_type_domain"]),
            Method::new("_compute_name", compute_sequence::_compute_name).depends(&[
                "posted_before",
                "state",
                "journal_id",
                "date",
                "move_type",
                "origin_payment_id",
            ]),
            Method::new(
                "_compute_name_placeholder",
                compute_sequence::_compute_name_placeholder,
            )
            .depends(&[
                "date",
                "journal_id",
                "move_type",
                "name",
                "posted_before",
                "sequence_number",
                "sequence_prefix",
                "state",
            ]),
            Method::new("_compute_highest_name", compute_sequence::_compute_highest_name)
                .depends(&["journal_id", "date"]),
            // `@deprecated("use `made_sequence_gap` is not computed anymore, use
            // `_update_sequence_made_gap` instead")` — no MethodFlags equivalent
            Method::new("_compute_made_sequence_gap", compute_sequence::_compute_made_sequence_gap),
            Method::new("_compute_type_name", compute_sequence::_compute_type_name)
                .depends_context(&["lang"])
                .depends(&["move_type"]),
            Method::new("_compute_secured", compute_sequence::_compute_secured)
                .depends(&["inalterable_hash"]),
            Method::new("_search_secured", compute_invoice::_search_secured),
            // the computes of lines 1062-1203 (compute_invoice.rs)
            Method::new(
                "_compute_always_tax_exigible",
                compute_invoice::_compute_always_tax_exigible,
            )
            .depends(&["line_ids.account_id.account_type"]),
            Method::new(
                "_compute_commercial_partner_id",
                compute_invoice::_compute_commercial_partner_id,
            )
            .depends(&["partner_id"]),
            Method::new(
                "_compute_partner_shipping_id",
                compute_invoice::_compute_partner_shipping_id,
            )
            .depends(&["partner_id"]),
            Method::new(
                "_compute_fiscal_position_id",
                compute_invoice::_compute_fiscal_position_id,
            )
            .depends(&["partner_id", "partner_shipping_id", "company_id", "move_type"]),
            Method::new(
                "_compute_partner_bank_id",
                compute_invoice::_compute_partner_bank_id,
            )
            .depends(&["bank_partner_id", "currency_id", "preferred_payment_method_line_id"]),
            Method::new(
                "_compute_invoice_payment_term_id",
                compute_invoice::_compute_invoice_payment_term_id,
            )
            .depends(&["partner_id"]),
            Method::new("_compute_invoice_date_due", compute_invoice::_compute_invoice_date_due)
                .depends(&["needed_terms"]),
            Method::new("_compute_delivery_date", compute_invoice::_compute_delivery_date),
            Method::new(
                "_compute_show_delivery_date",
                compute_invoice::_compute_show_delivery_date,
            )
            .depends(&["delivery_date"]),
            Method::new("_compute_taxable_supply_date", compute_invoice::_compute_taxable_supply_date),
            Method::new(
                "_compute_show_taxable_supply_date",
                compute_invoice::_compute_show_taxable_supply_date,
            ),
            Method::new(
                "_compute_taxable_supply_date_placeholder",
                compute_invoice::_compute_taxable_supply_date_placeholder,
            ),
            Method::new("_compute_currency_id", compute_invoice::_compute_currency_id).depends(&[
                "journal_id",
                "statement_line_id",
            ]),
            Method::new(
                "_get_invoice_currency_rate_date",
                compute_invoice::_get_invoice_currency_rate_date,
            ),
            Method::new(
                "_get_default_currency_rate_date",
                compute_invoice::_get_default_currency_rate_date,
            ),
            Method::new(
                "_get_expected_currency_rate_at",
                compute_invoice::_get_expected_currency_rate_at,
            ),
            Method::new(
                "_compute_expected_currency_rate",
                compute_invoice::_compute_expected_currency_rate,
            )
            .depends(&["currency_id", "company_currency_id", "company_id", "invoice_date", "taxable_supply_date"]),
            Method::new(
                "_compute_invoice_currency_rate",
                compute_invoice::_compute_invoice_currency_rate,
            )
            .depends(&["currency_id", "company_currency_id", "company_id", "invoice_date", "taxable_supply_date"]),
            Method::new("_compute_direction_sign", compute_invoice::_compute_direction_sign)
                .depends(&["move_type"]),
            // the computes of lines 1212-1500 (compute_amounts.rs)
            Method::new("_compute_amount", compute_amounts::_compute_amount).depends(&[
                "line_ids.balance",
                "line_ids.amount_currency",
                "line_ids.amount_residual",
                "line_ids.amount_residual_currency",
                "tax_totals",
                "state",
            ]),
            Method::new("_compute_payment_state", compute_amounts::_compute_payment_state).depends(&[
                "amount_residual",
                "move_type",
                "state",
                "company_id",
                "reconciled_payment_ids.state",
            ]),
            Method::new(
                "_compute_status_in_payment",
                compute_amounts::_compute_status_in_payment,
            )
            .depends(&["payment_state", "state", "is_move_sent"]),
            Method::new(
                "_compute_sql_status_in_payment",
                sql_computes::_compute_sql_status_in_payment,
            ),
            Method::new("_compute_payment_count", compute_amounts::_compute_payment_count)
                .depends(&["reconciled_payment_ids"]),
            Method::new(
                "_compute_adjusting_entries_count",
                compute_amounts::_compute_adjusting_entries_count,
            )
            .depends(&["adjusting_entries_move_ids"]),
            Method::new(
                "_compute_adjusting_entry_origin_moves_count",
                compute_amounts::_compute_adjusting_entry_origin_moves_count,
            )
            .depends(&["adjusting_entry_origin_move_ids"]),
            Method::new(
                "_compute_adjusting_entry_origin_label",
                compute_amounts::_compute_adjusting_entry_origin_label,
            )
            .depends_context(&["lang"])
            .depends(&["adjusting_entry_origin_move_ids"]),
            Method::new("_compute_needed_terms", compute_amounts::_compute_needed_terms).depends(&[
                "invoice_payment_term_id",
                "invoice_date",
                "currency_id",
                "amount_total_in_currency_signed",
                "invoice_date_due",
            ]),
            Method::new("_compute_show_journal", compute_amounts::_compute_show_journal)
                .depends(&["suitable_journal_ids"]),
            // the computes of lines 1502-1581 (compute_widgets.rs)
            Method::new("_compute_reversal_move_count", compute_widgets::_compute_reversal_move_count)
                .depends(&["reversal_move_ids"]),
            Method::new(
                "_compute_payments_widget_to_reconcile_info",
                compute_widgets::_compute_payments_widget_to_reconcile_info,
            )
            .depends(&["commercial_partner_id"]),
            Method::new(
                "_compute_invoice_has_outstanding",
                compute_widgets::_compute_invoice_has_outstanding,
            )
            .depends(&["invoice_outstanding_credits_debits_widget"]),
            Method::new(
                "_compute_preferred_payment_method_line_id",
                compute_widgets::_compute_preferred_payment_method_line_id,
            )
            .depends(&["partner_id", "company_id"]),
        ]
    }
}
