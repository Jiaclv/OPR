//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod account;
pub mod account_cash_flow_report;
pub mod account_fiscal_position;
pub mod account_generic_tax_report;
pub mod account_journal_report;
pub mod account_merge_wizard;
pub mod account_report;
pub mod account_report_2;
pub mod account_report_3;
pub mod account_report_4;
pub mod account_report_5;
pub mod account_report_6;
pub mod account_report_7;
pub mod account_report_snapshot;
pub mod account_return;
pub mod account_return_2;
pub mod account_return_3;
pub mod account_sales_report;
pub mod bank_reconciliation_report;
pub mod res_company;
#[path = "wizard/account_change_lock_date.rs"]
pub mod account_change_lock_date;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(account::defs());
    all.extend(account_cash_flow_report::defs());
    all.extend(account_fiscal_position::defs());
    all.extend(account_generic_tax_report::defs());
    all.extend(account_journal_report::defs());
    all.extend(account_merge_wizard::defs());
    all.extend(account_report::defs());
    all.extend(account_report_2::defs());
    all.extend(account_report_3::defs());
    all.extend(account_report_4::defs());
    all.extend(account_report_5::defs());
    all.extend(account_report_6::defs());
    all.extend(account_report_7::defs());
    all.extend(account_report_snapshot::defs());
    all.extend(account_return::defs());
    all.extend(account_return_2::defs());
    all.extend(account_return_3::defs());
    all.extend(account_sales_report::defs());
    all.extend(bank_reconciliation_report::defs());
    all.extend(res_company::defs());
    all.extend(account_change_lock_date::defs());
    all
}
