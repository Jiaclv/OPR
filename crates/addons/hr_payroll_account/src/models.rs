//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod account_chart_template;
#[path = "wizard/account_payment_register.rs"]
pub mod account_payment_register;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(account_chart_template::defs());
    all.extend(account_payment_register::defs());
    all
}
