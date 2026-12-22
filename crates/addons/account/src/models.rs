//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod account_account;
pub mod account_account_2;
pub mod account_account_tag;
pub mod account_bank_statement_line;
pub mod account_document_import_mixin;
pub mod account_journal;
pub mod account_journal_dashboard;
pub mod account_lock_exception;
pub mod account_move;
pub mod account_move_2;
pub mod account_move_3;
pub mod account_move_4;
pub mod account_move_5;
pub mod account_move_6;
pub mod account_move_7;
pub mod account_move_line;
pub mod account_move_line_2;
pub mod account_move_line_3;
pub mod account_move_line_tax_details;
pub mod account_partial_reconcile;
pub mod account_payment;
pub mod account_payment_term;
pub mod account_report;
pub mod account_tax;
pub mod account_tax_2;
pub mod account_tax_3;
pub mod account_tax_4;
pub mod account_tax_5;
pub mod chart_template;
pub mod chart_template_2;
pub mod chart_template_3;
pub mod company;
pub mod company_2;
pub mod company_3;
pub mod decimal_precision;
pub mod partner;
pub mod product;
pub mod res_currency;
#[path = "wizard/account_automatic_entry_wizard.rs"]
pub mod account_automatic_entry_wizard;
#[path = "wizard/account_move_send_wizard.rs"]
pub mod account_move_send_wizard;
#[path = "wizard/account_payment_register.rs"]
pub mod account_payment_register;
#[path = "wizard/account_resequence.rs"]
pub mod account_resequence;
#[path = "report/account_hash_integrity_templates.rs"]
pub mod account_hash_integrity_templates;
#[path = "tools/after_commit.rs"]
pub mod after_commit;
#[path = "tools/dict_to_xml.rs"]
pub mod dict_to_xml;
#[path = "tools/structured_reference.rs"]
pub mod structured_reference;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(account_account::defs());
    all.extend(account_account_2::defs());
    all.extend(account_account_tag::defs());
    all.extend(account_bank_statement_line::defs());
    all.extend(account_document_import_mixin::defs());
    all.extend(account_journal::defs());
    all.extend(account_journal_dashboard::defs());
    all.extend(account_lock_exception::defs());
    all.extend(account_move::defs());
    all.extend(account_move_2::defs());
    all.extend(account_move_3::defs());
    all.extend(account_move_4::defs());
    all.extend(account_move_5::defs());
    all.extend(account_move_6::defs());
    all.extend(account_move_7::defs());
    all.extend(account_move_line::defs());
    all.extend(account_move_line_2::defs());
    all.extend(account_move_line_3::defs());
    all.extend(account_move_line_tax_details::defs());
    all.extend(account_partial_reconcile::defs());
    all.extend(account_payment::defs());
    all.extend(account_payment_term::defs());
    all.extend(account_report::defs());
    all.extend(account_tax::defs());
    all.extend(account_tax_2::defs());
    all.extend(account_tax_3::defs());
    all.extend(account_tax_4::defs());
    all.extend(account_tax_5::defs());
    all.extend(chart_template::defs());
    all.extend(chart_template_2::defs());
    all.extend(chart_template_3::defs());
    all.extend(company::defs());
    all.extend(company_2::defs());
    all.extend(company_3::defs());
    all.extend(decimal_precision::defs());
    all.extend(partner::defs());
    all.extend(product::defs());
    all.extend(res_currency::defs());
    all.extend(account_automatic_entry_wizard::defs());
    all.extend(account_move_send_wizard::defs());
    all.extend(account_payment_register::defs());
    all.extend(account_resequence::defs());
    all.extend(account_hash_integrity_templates::defs());
    all.extend(after_commit::defs());
    all.extend(dict_to_xml::defs());
    all.extend(structured_reference::defs());
    all
}
