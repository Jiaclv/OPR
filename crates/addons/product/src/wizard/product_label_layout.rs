//! Port of `odoo/addons/product/wizard: product_label_layout.py (198) and
//! update_product_attribute_value.py (73)` (unit
//! product-wiz-product_label_layout): the label printing wizard
//! (`product.label.layout`, a `models.TransientModel`) and the attribute
//! value update wizard (`update.product.attribute.value`). One submodule per
//! Python file next to this entry file, each holding the `ModelDef` of its
//! class and the bodies of its methods: `label_layout`
//! (`ProductLabelLayout`) and `update_attribute_value`
//! (`UpdateProductAttributeValue`).

#[path = "product_label_layout/shared.rs"]
pub mod shared;
#[path = "product_label_layout/label_layout.rs"]
pub mod label_layout;
#[path = "product_label_layout/update_attribute_value.rs"]
pub mod update_attribute_value;

use std::sync::Arc;

// The unit convention: every file starts with the prelude import. This file
// only describes metadata, so nothing of the prelude is used yet (the
// submodules carry the bodies).
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(label_layout::ProductLabelLayout),
        Arc::new(update_attribute_value::UpdateProductAttributeValue),
    ]
}

#[cfg(test)]
#[path = "product_label_layout/tests.rs"]
mod tests;
