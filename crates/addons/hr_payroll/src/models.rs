//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod base_document_layout;
pub mod hr_payroll_employee_declaration;
pub mod hr_payroll_warning;
pub mod hr_payslip;
pub mod hr_payslip_2;
pub mod hr_payslip_3;
pub mod hr_payslip_input;
pub mod hr_rule_parameter;
pub mod hr_salary_rule;
pub mod hr_version;
pub mod payroll_config_settings;
#[path = "wizard/hr_payroll_payment_report_wizard.rs"]
pub mod hr_payroll_payment_report_wizard;
#[path = "report/hr_payroll_contribution_register.rs"]
pub mod hr_payroll_contribution_register;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(base_document_layout::defs());
    all.extend(hr_payroll_employee_declaration::defs());
    all.extend(hr_payroll_warning::defs());
    all.extend(hr_payslip::defs());
    all.extend(hr_payslip_2::defs());
    all.extend(hr_payslip_3::defs());
    all.extend(hr_payslip_input::defs());
    all.extend(hr_rule_parameter::defs());
    all.extend(hr_salary_rule::defs());
    all.extend(hr_version::defs());
    all.extend(payroll_config_settings::defs());
    all.extend(hr_payroll_payment_report_wizard::defs());
    all.extend(hr_payroll_contribution_register::defs());
    all
}
