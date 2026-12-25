//! Port of `odoo/addons/product/models/res_country_group.py` (unit
//! product-mdl-product_template_attribute_line): `ResCountryGroup` — the
//! `_inherit = 'res.country.group'` extension of the product addon.

// The unit convention: every file starts with the prelude import. This file
// only describes a field, so nothing of the prelude is used yet.
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `class ResCountryGroup(models.Model)` (res_country_group.py:7).
pub struct ResCountryGroup;

impl ModelDef for ResCountryGroup {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.country.group'`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.country.group"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // the relation table and columns are explicit in the Python source
            FieldDef::many2many(
                "pricelist_ids",
                "product.pricelist",
                "res_country_group_pricelist_rel",
                "res_country_group_id",
                "pricelist_id",
            )
            .string("Pricelists"),
        ]
    }
}
