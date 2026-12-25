//! Port of `odoo/addons/product/models: product_supplierinfo.py (145) and
//! product_tag.py (58)` (unit product-mdl-product_supplierinfo): the vendor
//! pricelist lines (`product.supplierinfo`) and the product tags
//! (`product.tag`). One submodule per Python file next to this entry file,
//! each holding the `ModelDef` of its class and the bodies of its methods:
//! `supplierinfo` (`ProductSupplierinfo`) and `product_tag` (`ProductTag`).

#[path = "product_supplierinfo/shared.rs"]
pub mod shared;
#[path = "product_supplierinfo/supplierinfo.rs"]
pub mod supplierinfo;
#[path = "product_supplierinfo/product_tag.rs"]
pub mod product_tag;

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
    vec![Arc::new(supplierinfo::ProductSupplierinfo), Arc::new(product_tag::ProductTag)]
}

#[cfg(test)]
#[path = "product_supplierinfo/tests.rs"]
mod tests;
