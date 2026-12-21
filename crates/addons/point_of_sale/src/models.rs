//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod account_account;
pub mod pos_config;
pub mod pos_load_mixin;
pub mod pos_order;
pub mod pos_order_2;
pub mod pos_order_line;
pub mod pos_session;
pub mod product_combo;
pub mod res_config_settings;
#[path = "wizard/pos_confirmation_wizard.rs"]
pub mod pos_confirmation_wizard;
#[path = "report/pos_invoice.rs"]
pub mod pos_invoice;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(account_account::defs());
    all.extend(pos_config::defs());
    all.extend(pos_load_mixin::defs());
    all.extend(pos_order::defs());
    all.extend(pos_order_2::defs());
    all.extend(pos_order_line::defs());
    all.extend(pos_session::defs());
    all.extend(product_combo::defs());
    all.extend(res_config_settings::defs());
    all.extend(pos_confirmation_wizard::defs());
    all.extend(pos_invoice::defs());
    all
}
