//! Port of `odoo/addons/product/models/product_combo_item.py` (unit
//! product-mdl-ir_attachment): `ProductComboItem` (`product.combo.item`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class ProductComboItem(models.Model)` (product_combo_item.py:7).
pub struct ProductComboItem;

impl ModelDef for ProductComboItem {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.combo.item") // _name
            .description("Product Combo Item") // _description
            .check_company_auto(true) // _check_company_auto
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("company_id", "res.company").related("combo_id.company_id").precompute(true).store(true),
            FieldDef::many2one("combo_id", "product.combo").ondelete("cascade").required(true).index(true),
            FieldDef::many2one("product_id", "product.product")
                .string("Options")
                .ondelete("restrict")
                .domain(v!([v!(["type", "!=", "combo"])]))
                .required(true)
                .index(true)
                .check_company(true),
            FieldDef::many2one("currency_id", "res.currency").related("product_id.currency_id"),
            FieldDef::float("lst_price").string("Original Price").min_display_digits("Product Price").related("product_id.lst_price"),
            FieldDef::float("extra_price").string("Extra Price").min_display_digits("Product Price").default(v!(0.0)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.constrains('product_id')
            Method::new("_check_product_id_no_combo", _check_product_id_no_combo).constrains(&["product_id"]),
        ]
    }
}

method! {
    /// `_check_product_id_no_combo(self)` (product_combo_item.py:32),
    /// `@api.constrains('product_id')`.
    pub async fn _check_product_id_no_combo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for combo_item in recs.iter() {
            if combo_item.recs("product_id").await?.get("type").await?.as_str() == Some("combo") {
                return Err(OdooError::validation("A combo choice can't contain products of type \"combo\"."));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = ProductComboItem;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.combo.item"));
        assert_eq!(meta.description.as_deref(), Some("Product Combo Item"));
        assert_eq!(meta.check_company_auto, Some(true));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["company_id", "combo_id", "product_id", "currency_id", "lst_price", "extra_price"]);
        let company_id = fields.iter().find(|f| f.name == "company_id").unwrap();
        assert_eq!(company_id.related.as_deref(), Some("combo_id.company_id"));
        assert_eq!(company_id.precompute, Some(true));
        assert_eq!(company_id.store, Some(true));
        let product_id = fields.iter().find(|f| f.name == "product_id").unwrap();
        let odoo_orm::fields::FieldArgs::Many2one { check_company, domain, .. } = &product_id.args else {
            panic!("product_id is not a many2one");
        };
        assert_eq!(*check_company, Some(true));
        let odoo_orm::fields::DomainSpec::Static(domain) = domain else {
            panic!("the product_id domain should be static");
        };
        assert_eq!(domain.to_json(), v!([v!(["type", "!=", "combo"])]).to_json());
        let lst_price = fields.iter().find(|f| f.name == "lst_price").unwrap();
        assert_eq!(lst_price.related.as_deref(), Some("product_id.lst_price"));

        let methods = def.methods();
        assert_eq!(methods.iter().map(|m| m.name).collect::<Vec<_>>(), vec!["_check_product_id_no_combo"]);
        assert_eq!(methods[0].flags.constrains, vec!["product_id"]);
    }

    #[tokio::test]
    async fn test_check_product_id_no_combo_rejects_combo_products() {
        let mut registry = Registry::init("product_combo_item_test", Vec::new());
        let mut class = ModelClass::new("product.combo.item", ProductComboItem.meta());
        for field in [FieldDef::id(), FieldDef::many2one("product_id", "product.product")] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.combo.item", &name);
            class.fields.insert(name, field);
        }
        registry.set_model("product.combo.item", Arc::new(class));
        let mut product = ModelClass::new("product.product", ModelMeta::new("product.product"));
        for field in [FieldDef::id(), FieldDef::char("type")] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.product", &name);
            product.fields.insert(name, field);
        }
        registry.set_model("product.product", Arc::new(product));
        let env = Environment::null_cursor(Arc::new(registry));

        let combo_product = env.model("product.product").browse(vec![Id::Db(1)]);
        combo_product.update_cache(vals! {"type": "combo"}, false).await.unwrap();
        let recs = env.model("product.combo.item").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"product_id": 1}, false).await.unwrap();
        let check = ProductComboItem.methods().into_iter().find(|m| m.name == "_check_product_id_no_combo").unwrap();
        let err = (check.func)(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
            .await
            .unwrap_err();
        assert!(
            format!("{err}").contains("A combo choice can't contain products of type \"combo\"."),
            "unexpected error: {err}"
        );

        // a non-combo product passes
        combo_product.update_cache(vals! {"type": "product"}, false).await.unwrap();
        (check.func)(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
            .await
            .unwrap();
    }
}
