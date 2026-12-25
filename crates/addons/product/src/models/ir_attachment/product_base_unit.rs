//! Port of `odoo/addons/product/models/product_base_unit.py` (unit
//! product-mdl-ir_attachment): `ProductBaseUnit` (`product.base.unit`).

// The unit convention: every file starts with the prelude import. This file
// only describes metadata (a fields-only model), so nothing of the preludes
// is used yet.
#[allow(unused_imports)]
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;
#[allow(unused_imports)]
use odoo_orm::prelude::*;

/// `class ProductBaseUnit(models.Model)` (product_base_unit.py:4).
pub struct ProductBaseUnit;

impl ModelDef for ProductBaseUnit {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.base.unit") // _name
            .description("Unit of Measure for price per unit on products.") // _description
            .order("name") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::char("name")
            .help("Define a custom unit to display in the price per unit of measure field.")
            .required(true)
            .translate(true)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = ProductBaseUnit;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.base.unit"));
        assert_eq!(meta.description.as_deref(), Some("Unit of Measure for price per unit on products."));
        assert_eq!(meta.order.as_deref(), Some("name"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["name"]);
        let name = fields.iter().find(|f| f.name == "name").unwrap();
        assert!(name.required == Some(true) && name.is_translated());
        // the class declares no method
        assert!(def.methods().is_empty());
    }
}
