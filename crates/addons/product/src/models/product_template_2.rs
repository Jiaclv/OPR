//! Port of `odoo/addons/product/models/product_template.py` lines 1481-1900
//! (unit product-mdl-product_template_2): the second methods part of
//! `ProductTemplate` (`product.template`) — the variant combination getters
//! and creators, the placeholder filenames, the contextual pricing helpers,
//! the uom helpers and the demo data setup.
//!
//! The class head (meta attributes and fields) and the methods whose `def`
//! lies before line 1481 belong to the `product_template.rs` unit; this unit
//! is a pure `_inherit` extension (contract §13): the `ModelDef` declares no
//! field, it only registers the methods of the line range, in file order.
//! The bodies live in the submodules next to this file: `shared` (the
//! `Value`-boundary plumbing of the dynamic calls), `variants` (the
//! combination machinery, :1481-1783), `pricing` (the contextual price
//! helpers, :1825-1852) and `misc` (placeholders, empty-list help, import
//! templates, uoms and the demo setup, :1785-1900).
//!
//! Cross-method calls (`_get_variant_for_combination`,
//! `has_dynamic_attributes`, `_is_combination_possible`, ...) go through
//! `recs.call(...)` like Python's virtual dispatch: the overrides of the
//! other addons must stay reachable, and the defining implementations live
//! in the `product_template.rs` unit.

#[path = "product_template_2/shared.rs"]
pub mod shared;
#[path = "product_template_2/variants.rs"]
pub mod variants;

use std::sync::Arc;

// The unit convention: every file starts with the prelude import. This file
// only describes metadata, so nothing of the prelude is used yet (the
// submodules carry the bodies).
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

/// The `_inherit = 'product.template'` extension holding the methods of
/// product_template.py:1481-1900 (the defining class of `product.template`
/// is the `product_template.rs` unit).
pub struct ProductTemplateMethods;

impl ModelDef for ProductTemplateMethods {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'product.template'`, no `_name`: a pure extension.
        ModelMeta::extending(&["product.template"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the fields of the class belong to the defining unit (`product_template.rs`)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === THE VARIANT COMBINATION MACHINERY (product_template.py:1481-1783,
            //     variants.rs) ===
            Method::new("_create_product_variant", variants::_create_product_variant),
            Method::new(
                "_create_first_product_variant",
                variants::_create_first_product_variant,
            ),
            // @api.ormcache('self.id', 'frozenset(filtered_combination.ids)')
            Method::new(
                "_get_variant_id_for_combination",
                variants::_get_variant_id_for_combination,
            )
            .ormcache("default", &["self.id", "frozenset(filtered_combination.ids)"]),
            // @api.ormcache('self.id')
            Method::new(
                "_get_first_possible_variant_id",
                variants::_get_first_possible_variant_id,
            )
            .ormcache("default", &["self.id"]),
            Method::new(
                "_get_first_possible_combination",
                variants::_get_first_possible_combination,
            ),
            Method::new(
                "_get_first_available_combination",
                variants::_get_first_available_combination,
            ),
            Method::new("_cartesian_product", variants::_cartesian_product),
            Method::new("_get_possible_combinations", variants::_get_possible_combinations),
            Method::new(
                "_get_closest_possible_combination",
                variants::_get_closest_possible_combination,
            ),
            Method::new(
                "_get_closest_possible_combinations",
                variants::_get_closest_possible_combinations,
            ),
            // === PLACEHOLDERS, PRICE HELPERS, UOMS AND THE DEMO SETUP
            //     (product_template.py:1785-1900) ===
            Method::new("_get_placeholder_filename", misc::_get_placeholder_filename),
            Method::new(
                "_get_product_placeholder_filename",
                misc::_get_product_placeholder_filename,
            ),
            Method::new("get_single_product_variant", misc::get_single_product_variant),
            // @api.model
            Method::new("get_empty_list_help", misc::get_empty_list_help).model(),
            // @api.model
            Method::new("get_import_templates", misc::get_import_templates).model(),
            Method::new("get_contextual_price", pricing::get_contextual_price),
            Method::new("_get_contextual_price", pricing::_get_contextual_price),
            Method::new("_get_contextual_pricelist", pricing::_get_contextual_pricelist),
            Method::new("_get_product_document_domain", pricing::_get_product_document_domain),
            Method::new("_get_list_price", pricing::_get_list_price),
            // @api.model
            Method::new("_service_tracking_blacklist", misc::_service_tracking_blacklist).model(),
            Method::new("_has_multiple_uoms", misc::_has_multiple_uoms),
            Method::new("_get_available_uoms", misc::_get_available_uoms),
            Method::new("_get_main_uom", misc::_get_main_uom),
            // @api.model
            Method::new("_demo_configure_variants", misc::_demo_configure_variants).model(),
        ]
    }
}

#[path = "product_template_2/pricing.rs"]
pub mod pricing;
#[path = "product_template_2/misc.rs"]
pub mod misc;

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ProductTemplateMethods)]
}

#[cfg(test)]
#[path = "product_template_2/tests.rs"]
mod tests;
