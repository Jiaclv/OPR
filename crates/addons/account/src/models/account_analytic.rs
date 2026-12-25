//! Port of the four analytic extensions of `odoo/addons/account/models/`:
//! `account_analytic_account.py`, `account_analytic_distribution_model.py`,
//! `account_analytic_line.py` and `account_analytic_plan.py` (unit
//! account-mdl-account_analytic).
//!
//! STATUS: not started.

/// The model classes of these files, in the order of the Python files (empty
/// until the unit is ported).
pub fn defs() -> Vec<std::sync::Arc<dyn odoo_orm::addon::ModelDef>> {
    Vec::new()
}
