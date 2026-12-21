//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod assets;
pub mod ir_http;
pub mod ir_qweb;
pub mod mixins;
pub mod res_lang;
pub mod website;
pub mod website_2;
pub mod website_3;
pub mod website_configurator_feature;
pub mod website_page_properties;
#[path = "wizard/base_language_install.rs"]
pub mod base_language_install;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(assets::defs());
    all.extend(ir_http::defs());
    all.extend(ir_qweb::defs());
    all.extend(mixins::defs());
    all.extend(res_lang::defs());
    all.extend(website::defs());
    all.extend(website_2::defs());
    all.extend(website_3::defs());
    all.extend(website_configurator_feature::defs());
    all.extend(website_page_properties::defs());
    all.extend(base_language_install::defs());
    all
}
