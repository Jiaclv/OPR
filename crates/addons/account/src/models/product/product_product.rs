//! Port of `class ProductProduct` (`odoo/addons/account/models/product.py`
//! lines 335-715, unit account-mdl-product): the `ModelDef` description of
//! the `product.product` extension — the catalog-section search field and the
//! tax string — plus the registration of its methods. The method bodies live
//! in the sibling [`super::product_product_methods`] module.

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

use super::product_product_methods;

/// `class ProductProduct(models.Model)` (product.py:335): the accounting
/// extension of `product.product`.
pub struct ProductProduct;

impl ModelDef for ProductProduct {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["product.product"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::boolean("catalog_is_in_selected_section")
                .search("_search_is_in_selected_catalog_section")
                .store(false),
            FieldDef::char("tax_string").compute("_compute_tax_string"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new(
                "_search_is_in_selected_catalog_section",
                product_product_methods::_search_is_in_selected_catalog_section,
            ),
            Method::new("_get_product_accounts", product_product_methods::_get_product_accounts),
            Method::new(
                "_get_tax_included_unit_price",
                product_product_methods::_get_tax_included_unit_price,
            ),
            Method::new(
                "_get_tax_included_unit_price_from_price",
                product_product_methods::_get_tax_included_unit_price_from_price,
            ),
            // @api.depends('lst_price', 'product_tmpl_id', 'taxes_id')
            // @api.depends_context('company')
            Method::new("_compute_tax_string", product_product_methods::_compute_tax_string)
                .depends(&["lst_price", "product_tmpl_id", "taxes_id"])
                .depends_context(&["company"]),
            // @api.model
            Method::new(
                "_adapt_price_unit_to_document_tax_mode",
                product_product_methods::_adapt_price_unit_to_document_tax_mode,
            )
            .model(),
            // -------------------------------------------------------------------------
            // EDI (product.py:486-668)
            // -------------------------------------------------------------------------
            Method::new(
                "_import_retrieve_product_from_barcode",
                product_product_methods::_import_retrieve_product_from_barcode,
            ),
            Method::new(
                "_import_retrieve_product_from_default_code",
                product_product_methods::_import_retrieve_product_from_default_code,
            ),
            Method::new(
                "_import_retrieve_product_from_supplierinfo",
                product_product_methods::_import_retrieve_product_from_supplierinfo,
            ),
            Method::new(
                "_import_retrieve_product_from_name",
                product_product_methods::_import_retrieve_product_from_name,
            ),
            // @api.model
            Method::new("_import_retrieve_product", product_product_methods::_import_retrieve_product).model(),
            Method::new(
                "_get_retrieval_product_search_plan",
                product_product_methods::_get_retrieval_product_search_plan,
            ),
            Method::new("_retrieve_product", product_product_methods::_retrieve_product),
            Method::new(
                "_get_product_domain_search_order",
                product_product_methods::_get_product_domain_search_order,
            ),
            Method::new("_get_price_diff_account", product_product_methods::_get_price_diff_account),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::addon::ModelDef;
    use odoo_orm::fields::MethodSpec;

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ProductProduct.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["catalog_is_in_selected_section", "tax_string"]);
        // `search="_search_is_in_selected_catalog_section", store=False`
        let catalog = &fields[0];
        assert_eq!(
            catalog.search.as_ref().and_then(MethodSpec::as_name),
            Some("_search_is_in_selected_catalog_section")
        );
        assert_eq!(catalog.store, Some(false));
        assert_eq!(
            fields[1].compute.as_ref().and_then(MethodSpec::as_name),
            Some("_compute_tax_string")
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ProductProduct.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_search_is_in_selected_catalog_section",
                "_get_product_accounts",
                "_get_tax_included_unit_price",
                "_get_tax_included_unit_price_from_price",
                "_compute_tax_string",
                "_adapt_price_unit_to_document_tax_mode",
                "_import_retrieve_product_from_barcode",
                "_import_retrieve_product_from_default_code",
                "_import_retrieve_product_from_supplierinfo",
                "_import_retrieve_product_from_name",
                "_import_retrieve_product",
                "_get_retrieval_product_search_plan",
                "_retrieve_product",
                "_get_product_domain_search_order",
                "_get_price_diff_account",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.model on the two model methods
        assert!(flags_of("_adapt_price_unit_to_document_tax_mode").model);
        assert!(flags_of("_import_retrieve_product").model);
        let depends_of = |name: &str| methods.iter().find(|m| m.name == name).unwrap().flags.depends.clone();
        assert_eq!(
            depends_of("_compute_tax_string"),
            vec![
                "lst_price".to_string(),
                "product_tmpl_id".to_string(),
                "taxes_id".to_string(),
            ]
        );
        assert_eq!(flags_of("_compute_tax_string").depends_context, vec!["company"]);
    }
}
