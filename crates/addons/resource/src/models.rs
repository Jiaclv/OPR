//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod res_company;
pub mod resource_calendar_attendance;
pub mod utils;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(res_company::defs());
    all.extend(resource_calendar_attendance::defs());
    all.extend(utils::defs());
    all
}
