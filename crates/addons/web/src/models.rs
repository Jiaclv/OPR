//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod base;
pub mod base_2;
pub mod ir_http;
pub mod extensions;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(base::defs());
    all.extend(base_2::defs());
    all.extend(ir_http::defs());
    all.extend(extensions::defs());
    all
}
