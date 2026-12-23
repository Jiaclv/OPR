//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod ir_attachment;
pub mod product_pricelist;
pub mod product_product;
pub mod product_supplierinfo;
pub mod product_template;
pub mod product_template_2;
pub mod product_template_attribute_line;
#[path = "wizard/product_label_layout.rs"]
pub mod product_label_layout;
#[path = "report/product_label_report.rs"]
pub mod product_label_report;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(ir_attachment::defs());
    all.extend(product_pricelist::defs());
    all.extend(product_product::defs());
    all.extend(product_supplierinfo::defs());
    all.extend(product_template::defs());
    all.extend(product_template_2::defs());
    all.extend(product_template_attribute_line::defs());
    all.extend(product_label_layout::defs());
    all.extend(product_label_report::defs());
    all
}
