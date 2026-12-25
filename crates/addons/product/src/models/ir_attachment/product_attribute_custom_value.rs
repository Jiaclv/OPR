//! Port of `odoo/addons/product/models/product_attribute_custom_value.py`
//! (unit product-mdl-ir_attachment): `ProductAttributeCustomValue`
//! (`product.attribute.custom.value`).

// The unit convention: every file starts with the prelude import; the
// odoo_orm prelude re-exports it, so the compiler may see this one as unused.
#[allow(unused_imports)]
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class ProductAttributeCustomValue(models.Model)`
/// (product_attribute_custom_value.py:6).
pub struct ProductAttributeCustomValue;

impl ModelDef for ProductAttributeCustomValue {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.attribute.custom.value") // _name
            .description("Product Attribute Custom Value") // _description
            .order("custom_product_template_attribute_value_id, id") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").compute("_compute_name"),
            FieldDef::many2one("custom_product_template_attribute_value_id", "product.template.attribute.value")
                .string("Attribute Value")
                .required(true)
                .ondelete("restrict"),
            FieldDef::char("custom_value").string("Custom Value"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('custom_product_template_attribute_value_id.display_name', 'custom_value')
            // @api.depends_context('lang')
            Method::new("_compute_name", _compute_name)
                .depends(&["custom_product_template_attribute_value_id.display_name", "custom_value"])
                .depends_context(&["lang"]),
            // @api.depends_context('lang')
            Method::new("_compute_display_name", _compute_display_name).depends_context(&["lang"]),
        ]
    }
}

method! {
    /// `_compute_name(self)` (product_attribute_custom_value.py:21),
    /// `@api.depends('custom_product_template_attribute_value_id.display_name', 'custom_value')`,
    /// `@api.depends_context('lang')`.
    pub async fn _compute_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // Python: `name = (record.custom_value or '').strip()`
            let custom_value = record.get("custom_value").await?;
            let name = if custom_value.is_truthy() { custom_value.to_string() } else { String::new() };
            let name = name.trim().to_string();
            let display_name =
                record.recs("custom_product_template_attribute_value_id").await?.get("display_name").await?;
            if display_name.is_truthy() {
                record.set("name", format!("{}: {name}", display_name.to_string())).await?;
            } else {
                record.set("name", name).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (product_attribute_custom_value.py:29),
    /// `@api.depends_context('lang')`: only the base computation.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cx.call_super(recs, args, kwargs).await?;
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
    use odoo_orm::method::MethodFn;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of the model.
    fn fn_of(name: &str) -> MethodFn {
        ProductAttributeCustomValue.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// The meta and fields of the class match the Python file.
    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let meta = ProductAttributeCustomValue.meta();
        assert_eq!(meta.name.as_deref(), Some("product.attribute.custom.value"));
        assert_eq!(meta.description.as_deref(), Some("Product Attribute Custom Value"));
        assert_eq!(
            meta.order.as_deref(),
            Some("custom_product_template_attribute_value_id, id")
        );

        let fields = ProductAttributeCustomValue.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["name", "custom_product_template_attribute_value_id", "custom_value"]);
        let name = fields.iter().find(|f| f.name == "name").unwrap();
        assert_eq!(name.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_name"));
        let ptav = fields.iter().find(|f| f.name == "custom_product_template_attribute_value_id").unwrap();
        assert_eq!(ptav.required, Some(true));
        assert_eq!(ptav.args.comodel(), Some("product.template.attribute.value"));
    }

    /// A registry with a bare custom-value class and a bare attribute-value
    /// comodel on the null cursor. The log-access columns are skipped
    /// (`log_access = False`): the composed registry adds them to every real
    /// model, the fixture does not.
    fn test_env() -> Environment {
        let mut registry = Registry::init("product_attribute_custom_value_test", Vec::new());
        let mut meta = ProductAttributeCustomValue.meta();
        meta.log_access = false;
        let mut class = ModelClass::new("product.attribute.custom.value", meta);
        let mut fields = vec![FieldDef::id(), FieldDef::char("display_name")];
        fields.extend(ProductAttributeCustomValue.fields());
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.attribute.custom.value", &name);
            class.fields.insert(name, field);
        }
        // most-derived first: the unit's methods go before the base ones
        // (the grouping is a `Vec`: indexmap is not a dependency of this crate)
        let mut all: Vec<Method> = ProductAttributeCustomValue.methods();
        all.extend(odoo_orm::models::base_model_methods());
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in all {
            let name = method.name.to_string();
            match chains.iter_mut().find(|(existing, _)| *existing == name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((name, vec![method])),
            }
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("product.attribute.custom.value", Arc::new(class));

        let mut ptav = ModelClass::new("product.template.attribute.value", ModelMeta::new("product.template.attribute.value"));
        for field in [FieldDef::id(), FieldDef::char("display_name"), FieldDef::char("name")] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.template.attribute.value", &name);
            ptav.fields.insert(name, field);
        }
        registry.set_model("product.template.attribute.value", Arc::new(ptav));
        Environment::null_cursor(Arc::new(registry))
    }

    /// A record with cached values, its comodel row seeded through the cache
    /// of the comodel environment.
    async fn custom_value(env: &Environment, id: i64, custom: &str, ptav_name: &str) -> Records {
        let ptav = env.model("product.template.attribute.value").browse(vec![Id::Db(100)]);
        ptav.update_cache(vals! {"display_name": ptav_name}, false).await.unwrap();
        let recs = env.model("product.attribute.custom.value").browse(vec![Id::Db(id)]);
        recs.update_cache(
            vals! {
                "custom_value": custom,
                "custom_product_template_attribute_value_id": 100,
            },
            false,
        )
        .await
        .unwrap();
        recs
    }

    #[tokio::test]
    async fn test_compute_name_prefixes_the_attribute_value() {
        let env = test_env();
        let recs = custom_value(&env, 1, "Large ", "Color").await;
        fn_of("_compute_name")(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
            .await
            .unwrap();
        assert_eq!(recs.get("name").await.unwrap(), v!("Color: Large"));
    }

    #[tokio::test]
    async fn test_compute_name_without_attribute_value() {
        let env = test_env();
        let recs = env.model("product.attribute.custom.value").browse(vec![Id::Db(1)]);
        recs.update_cache(
            vals! {"custom_value": " My text ", "custom_product_template_attribute_value_id": false},
            false,
        )
        .await
        .unwrap();
        fn_of("_compute_name")(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
            .await
            .unwrap();
        assert_eq!(recs.get("name").await.unwrap(), v!("My text"));
    }
}
