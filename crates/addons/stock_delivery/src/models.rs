//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod delivery_carrier;
#[path = "wizard/choose_delivery_carrier.rs"]
pub mod choose_delivery_carrier;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(delivery_carrier::defs());
    all.extend(choose_delivery_carrier::defs());
    all
}
