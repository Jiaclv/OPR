//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod account_move;
pub mod product_product;
pub mod product_template;
pub mod product_template_2;
pub mod product_template_attribute_line;
pub mod sale_order;
pub mod sale_order_2;
pub mod sale_order_3;
pub mod sale_order_line;
pub mod website;
pub mod website_checkout_step;
#[path = "report/sale_report.rs"]
pub mod sale_report;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(account_move::defs());
    all.extend(product_product::defs());
    all.extend(product_template::defs());
    all.extend(product_template_2::defs());
    all.extend(product_template_attribute_line::defs());
    all.extend(sale_order::defs());
    all.extend(sale_order_2::defs());
    all.extend(sale_order_3::defs());
    all.extend(sale_order_line::defs());
    all.extend(website::defs());
    all.extend(website_checkout_step::defs());
    all.extend(sale_report::defs());
    all
}
