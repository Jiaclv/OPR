//! Port of `odoo/addons/product/models/product_attribute.py` (unit
//! product-mdl-ir_attachment): `ProductAttribute` (`product.attribute`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

/// `class ProductAttribute(models.Model)` (product_attribute.py:7).
pub struct ProductAttribute;

impl ModelDef for ProductAttribute {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.attribute") // _name
            .description("Product Attribute") // _description
            // if you change this _order, keep it in sync with the method
            // `_sort_key_attribute_value` in `product.template`
            .order("sequence, id")
            // `_check_multi_checkbox_no_variant = models.Constraint(...)` —
            // the port strips the leading underscore of the class attribute
            // name, as Python's `Constraint.__set_name__` does
            .sql_constraint(SqlConstraint::new(
                "check_multi_checkbox_no_variant",
                "CHECK(display_type != 'multi' OR create_variant = 'no_variant')",
                "Multi-checkbox display type is not compatible with the creation of variants",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Attribute").required(true).translate(true),
            FieldDef::boolean("active")
                .default(v!(true))
                .help("If unchecked, it will allow you to hide the attribute without removing it."),
            FieldDef::selection(
                "create_variant",
                SelectionSpec::Static(vec![
                    ("always".into(), "Instantly".into()),
                    ("dynamic".into(), "Dynamically".into()),
                    ("no_variant".into(), "Never".into()),
                ]),
            )
            .default(v!("always"))
            .string("Variant Creation")
            .help(
                "- Instantly: All possible variants are created as soon as the attribute and its values are added to a product.\n        \
                 - Dynamically: Each variant is created only when its corresponding attributes and values are added to a sales order.\n        \
                 - Never: Variants are never created for the attribute.\n        \
                 Note: this cannot be changed once the attribute is used on a product.",
            )
            .required(true),
            FieldDef::selection(
                "display_type",
                SelectionSpec::Static(vec![
                    ("radio".into(), "Radio".into()),
                    ("pills".into(), "Pills".into()),
                    ("select".into(), "Select".into()),
                    ("color".into(), "Color".into()),
                    ("multi".into(), "Multi-checkbox".into()),
                    ("image".into(), "Image".into()),
                    ("range".into(), "Range".into()),
                ]),
            )
            .default(v!("radio"))
            .required(true)
            .help("The display type used in the Product Configurator."),
            FieldDef::integer("sequence").string("Sequence").help("Determine the display order").index(true).default(v!(20)),
            FieldDef::one2many("value_ids", "product.attribute.value", "attribute_id").string("Values").copy(true),
            FieldDef::one2many("template_value_ids", "product.template.attribute.value", "attribute_id")
                .string("Template Values"),
            FieldDef::one2many("attribute_line_ids", "product.template.attribute.line", "attribute_id").string("Lines"),
            // Python leaves the relation implicit; the setup computes it as
            // '%s_%s_rel' % sorted(product_attribute, product_template)
            FieldDef::many2many(
                "product_tmpl_ids",
                "product.template",
                "product_attribute_product_template_rel",
                "product_attribute_id",
                "product_template_id",
            )
            .string("Related Products")
            .compute("_compute_products")
            .store(true),
            FieldDef::integer("number_related_products").compute("_compute_number_related_products"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === COMPUTE METHODS ===
            // @api.depends('product_tmpl_ids')
            Method::new("_compute_number_related_products", _compute_number_related_products)
                .depends(&["product_tmpl_ids"]),
            // @api.depends('attribute_line_ids.active', 'attribute_line_ids.product_tmpl_id')
            Method::new("_compute_products", _compute_products)
                .depends(&["attribute_line_ids.active", "attribute_line_ids.product_tmpl_id"]),
            // === ONCHANGE METHODS ===
            // @api.onchange('display_type')
            Method::new("_onchange_display_type", _onchange_display_type).onchange(&["display_type"]),
            // === CRUD METHODS ===
            Method::new("write", write),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_used_on_product", _unlink_except_used_on_product).ondelete(false),
            // === ACTION METHODS ===
            Method::new("action_archive", action_archive),
            // @api.readonly
            Method::new("action_open_product_template_attribute_lines", action_open_product_template_attribute_lines)
                .readonly(),
            // === TOOLING ===
            Method::new("_without_no_variant_attributes", _without_no_variant_attributes),
        ]
    }
}

method! {
    /// `_compute_number_related_products(self)` (product_attribute.py:74),
    /// `@api.depends('product_tmpl_ids')`.
    pub async fn _compute_number_related_products(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // res = {attribute.id: count for attribute, count in
        //     self.env['product.template.attribute.line']._read_group(
        //         domain=[('attribute_id', 'in', self.ids), ('product_tmpl_id.active', '=', True)],
        //         groupby=['attribute_id'], aggregates=['__count'])}
        let ids_value = super::rec_ids_value(recs)?;
        let rows = super::ret_value(
            recs.model("product.template.attribute.line")
                .call(
                    "_read_group",
                    &[],
                    &vals! {
                        "domain": v!([v!(["attribute_id", "in", ids_value]), v!(["product_tmpl_id.active", "=", true])]),
                        "groupby": v!(["attribute_id"]),
                        "aggregates": v!(["__count"]),
                    },
                )
                .await?,
            "product.template.attribute.line._read_group",
        )?;
        // a row is a `(attribute_id, count)` tuple; the relational groupby
        // crosses as its id (contract §13)
        let mut counts = std::collections::HashMap::new();
        for row in rows.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            if let (Some(id), Some(count)) = (parts.first().and_then(Value::as_i64), parts.get(1).and_then(Value::to_i64)) {
                counts.insert(id, count);
            }
        }
        for pa in recs.iter() {
            let id = super::db_id(&pa.id()?).unwrap_or_default();
            pa.set("number_related_products", Value::Int(counts.get(&id).copied().unwrap_or(0))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_products(self)` (product_attribute.py:87),
    /// `@api.depends('attribute_line_ids.active', 'attribute_line_ids.product_tmpl_id')`.
    pub async fn _compute_products(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // templates_by_attribute = {attribute.id: templates for attribute, templates in
        //     self.env['product.template.attribute.line']._read_group(
        //         domain=[('attribute_id', 'in', self.ids)],
        //         groupby=['attribute_id'], aggregates=['product_tmpl_id:recordset'])}
        let ids_value = super::rec_ids_value(recs)?;
        let rows = super::ret_value(
            recs.model("product.template.attribute.line")
                .call(
                    "_read_group",
                    &[],
                    &vals! {
                        "domain": v!([v!(["attribute_id", "in", ids_value])]),
                        "groupby": v!(["attribute_id"]),
                        "aggregates": v!(["product_tmpl_id:recordset"]),
                    },
                )
                .await?,
            "product.template.attribute.line._read_group",
        )?;
        // a row is a `(attribute_id, templates)` tuple; the `:recordset`
        // aggregate crosses as the list of the template ids (contract §13)
        let mut templates_by_attribute = std::collections::HashMap::new();
        for row in rows.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            if let Some(id) = parts.first().and_then(Value::as_i64) {
                templates_by_attribute.insert(id, parts.get(1).cloned().unwrap_or(Value::Bool(false)));
            }
        }
        for pa in recs.with_context(vals! {"active_test": false}).iter() {
            let templates = match super::db_id(&pa.id()?) {
                Ok(id) => templates_by_attribute.get(&id).cloned().unwrap_or(Value::Bool(false)),
                Err(_) => Value::Bool(false),
            };
            // `pa.with_context(active_test=False).product_tmpl_ids = templates` —
            // a recordset value crosses as the id list
            pa.set("product_tmpl_ids", templates).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_display_type(self)` (product_attribute.py:102),
    /// `@api.onchange('display_type')`.
    pub async fn _onchange_display_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.get("display_type").await?.as_str() == Some("multi") && !recs.get("number_related_products").await?.is_truthy()
        {
            recs.set("create_variant", "no_variant").await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `write(vals)` (product_attribute.py:108): override to make sure
    /// attribute type can't be changed if it's used on a product template.
    ///
    /// This is important to prevent because changing the type would make
    /// existing combinations invalid without recomputing them, and recomputing
    /// them might take too long and we don't want to change products without
    /// the user knowing about it.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if let Some(create_variant) = vals.get("create_variant") {
            for pa in recs.iter() {
                let pa_variant = pa.get("create_variant").await?;
                let number_related_products = pa.get("number_related_products").await?;
                if !create_variant.py_eq(&pa_variant) && number_related_products.is_truthy() {
                    let attribute = pa.get("display_name").await?.to_string();
                    let products = pa.recs("product_tmpl_ids").await?.mapped("display_name").await?;
                    let products = products.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
                    return Err(OdooError::user(format!(
                        "You cannot change the Variants Creation Mode of the attribute {attribute} \
                         because it is used on the following products:\n{products}"
                    )));
                }
            }
        }
        let invalidate =
            vals.contains_key("sequence") && {
                let mut changed = false;
                if let Some(sequence) = vals.get("sequence") {
                    for record in recs.iter() {
                        if !record.get("sequence").await?.py_eq(sequence) {
                            changed = true;
                            break;
                        }
                    }
                }
                changed
            };
        cx.call_super(recs, args, kwargs).await?;
        if invalidate {
            // prefetched o2m have to be resequenced
            // (eg. product.template: attribute_line_ids)
            recs.env().flush_all().await?;
            recs.env().invalidate_all(true).await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_unlink_except_used_on_product(self)` (product_attribute.py:135),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_except_used_on_product(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pa in recs.iter() {
            if pa.get("number_related_products").await?.is_truthy() {
                let attribute = pa.get("display_name").await?.to_string();
                let products = pa.recs("product_tmpl_ids").await?.mapped("display_name").await?;
                let products = products.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
                return Err(OdooError::user(format!(
                    "You cannot delete the attribute {attribute} because it is used on the following products:\n{products}"
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_archive(self)` (product_attribute.py:147).
    pub async fn action_archive(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for attribute in recs.iter() {
            if attribute.get("number_related_products").await?.is_truthy() {
                return Err(OdooError::user(
                    "You cannot archive this attribute as there are still products linked to it",
                ));
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `action_open_product_template_attribute_lines(self)`
    /// (product_attribute.py:156), `@api.readonly`.
    pub async fn action_open_product_template_attribute_lines(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(vals! {
            "type": "ir.actions.act_window",
            "name": "Products",
            "res_model": "product.template.attribute.line",
            "view_mode": "list,form",
            "domain": v!([
                v!(["attribute_id", "=", super::db_id(&recs.id()?)?]),
                v!(["product_tmpl_id.active", "=", true]),
            ]),
        }.into()))
    }
}

method! {
    /// `_without_no_variant_attributes(self)` (product_attribute.py:168).
    pub async fn _without_no_variant_attributes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let filtered = recs
            .filtered(|pa| {
                Box::pin(async move { Ok(pa.get("create_variant").await?.as_str() != Some("no_variant")) })
            })
            .await?;
        Ok(filtered.into())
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
    use odoo_orm::method::MethodFn;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of the model.
    fn fn_of(name: &str) -> MethodFn {
        ProductAttribute.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// The meta, fields and methods of the class match the Python file.
    #[test]
    fn test_meta_fields_and_methods_match_the_python_definitions() {
        let def = ProductAttribute;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.attribute"));
        assert_eq!(meta.description.as_deref(), Some("Product Attribute"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "check_multi_checkbox_no_variant");

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "active",
                "create_variant",
                "display_type",
                "sequence",
                "value_ids",
                "template_value_ids",
                "attribute_line_ids",
                "product_tmpl_ids",
                "number_related_products",
            ]
        );
        let name = fields.iter().find(|f| f.name == "name").unwrap();
        assert_eq!(name.string.as_deref(), Some("Attribute"));
        assert!(name.required == Some(true) && name.is_translated());
        let sequence = fields.iter().find(|f| f.name == "sequence").unwrap();
        assert!(
            matches!(&sequence.default, Some(odoo_orm::fields::MethodSpec::Static(value)) if value == &v!(20)),
            "the sequence default should be the constant 20"
        );
        let templates = fields.iter().find(|f| f.name == "product_tmpl_ids").unwrap();
        assert_eq!(templates.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_products"));
        assert_eq!(templates.store, Some(true));

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_number_related_products",
                "_compute_products",
                "_onchange_display_type",
                "write",
                "_unlink_except_used_on_product",
                "action_archive",
                "action_open_product_template_attribute_lines",
                "_without_no_variant_attributes",
            ]
        );
        let ondelete = methods.iter().find(|m| m.name == "_unlink_except_used_on_product").unwrap();
        assert_eq!(ondelete.flags.ondelete, Some(odoo_orm::decorators::OndeleteFlag { at_uninstall: false }));
        let readonly = methods.iter().find(|m| m.name == "action_open_product_template_attribute_lines").unwrap();
        assert!(readonly.flags.readonly);
    }

    /// A registry with bare `product.attribute` classes on the null cursor;
    /// the unit's methods ride on top of the base ones. The log-access columns
    /// are skipped (`log_access = False`): the composed registry adds them to
    /// every real model, the fixture does not.
    fn test_env() -> Environment {
        let mut registry = Registry::init("product_attribute_test", Vec::new());
        let mut meta = ProductAttribute.meta();
        meta.log_access = false;
        let mut class = ModelClass::new("product.attribute", meta);
        let mut fields = vec![FieldDef::id(), FieldDef::char("display_name")];
        fields.extend(ProductAttribute.fields());
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.attribute", &name);
            class.fields.insert(name, field);
        }
        // most-derived first: the unit's methods go before the base ones
        // (the grouping is a `Vec`: indexmap is not a dependency of this crate)
        let mut all: Vec<Method> = ProductAttribute.methods();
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
        registry.set_model("product.attribute", Arc::new(class));
        // the comodels the methods look up (`env.model` panics on a missing
        // model): the computes and the error paths browse their (empty)
        // recordsets, and `_read_group` needs the base methods
        for model in ["product.template", "product.template.attribute.line"] {
            let mut class = ModelClass::new(model, {
                let mut meta = ModelMeta::new(model);
                meta.log_access = false;
                meta
            });
            class.fields.insert("id".to_string(), FieldDef::id());
            class.fields.insert("display_name".to_string(), FieldDef::char("display_name"));
            if model == "product.template.attribute.line" {
                // the `_read_group` leaves of the computes
                for field in [
                    ("attribute_id", FieldDef::many2one("attribute_id", "product.attribute")),
                    ("product_tmpl_id", FieldDef::many2one("product_tmpl_id", "product.template")),
                    ("active", FieldDef::boolean("active").store(true)),
                ] {
                    let name = field.0.to_string();
                    let mut field = field.1;
                    field.setup_attrs(model, &name);
                    class.fields.insert(name, field);
                }
            }
            if model == "product.template" {
                // the `('product_tmpl_id.active', '=', True)` leaf joins it
                class.fields.insert("active".to_string(), FieldDef::boolean("active").store(true));
            }
            let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
            for method in odoo_orm::models::base_model_methods() {
                let name = method.name.to_string();
                match chains.iter_mut().find(|(existing, _)| *existing == name) {
                    Some((_, methods)) => methods.push(method),
                    None => chains.push((name, vec![method])),
                }
            }
            for (name, methods) in chains {
                class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
            }
            registry.set_model(model, Arc::new(class));
        }
        Environment::null_cursor(Arc::new(registry))
    }

    /// An attribute record with cached values (`update_cache`, validate=false:
    /// no field access checks, like the compute paths).
    async fn attribute(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("product.attribute").browse(vec![Id::Db(id)]);
        recs.update_cache(values, false).await.unwrap();
        recs
    }

    #[tokio::test]
    async fn test_compute_number_related_products_defaults_to_zero() {
        // the null cursor groups no row: every attribute gets 0
        let env = test_env();
        let recs = attribute(&env, 1, vals! {"number_related_products": 0}).await;
        fn_of("_compute_number_related_products")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("number_related_products").await.unwrap(), v!(0));
    }

    #[tokio::test]
    async fn test_onchange_display_type_multi_sets_no_variant() {
        let env = test_env();
        let recs = attribute(
            &env,
            1,
            vals! {"display_type": "multi", "number_related_products": 0, "create_variant": "always"},
        )
        .await;
        fn_of("_onchange_display_type")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("create_variant").await.unwrap(), v!("no_variant"));
    }

    #[tokio::test]
    async fn test_onchange_display_type_keeps_variant_with_products() {
        let env = test_env();
        let recs = attribute(
            &env,
            1,
            vals! {"display_type": "multi", "number_related_products": 3, "create_variant": "always"},
        )
        .await;
        fn_of("_onchange_display_type")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("create_variant").await.unwrap(), v!("always"));
    }

    #[tokio::test]
    async fn test_write_rejects_used_create_variant_change() {
        let env = test_env();
        let recs = attribute(
            &env,
            1,
            vals! {"create_variant": "always", "number_related_products": 2, "display_name": "Color"},
        )
        .await;
        let err = recs
            .call("write", &[Value::Object(vals! {"create_variant": "dynamic"})], &Object::new())
            .await
            .unwrap_err();
        assert!(
            format!("{err}").contains("You cannot change the Variants Creation Mode of the attribute Color"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn test_write_allows_unused_create_variant_change() {
        let env = test_env();
        let recs = attribute(
            &env,
            1,
            vals! {"create_variant": "always", "number_related_products": 0, "display_name": "Color"},
        )
        .await;
        recs.call("write", &[Value::Object(vals! {"create_variant": "dynamic"})], &Object::new())
            .await
            .unwrap();
        assert_eq!(recs.get("create_variant").await.unwrap(), v!("dynamic"));
    }

    #[tokio::test]
    async fn test_write_resequences_on_sequence_change() {
        let env = test_env();
        let recs = attribute(&env, 1, vals! {"sequence": 20}).await;
        // a sequence change flushes and invalidates the environment
        // (`env.flush_all()` + `env.invalidate_all()`), then runs the base
        // write
        recs.call("write", &[Value::Object(vals! {"sequence": 30})], &Object::new()).await.unwrap();
        // after `invalidate_all()` the sequence is out of the cache and the
        // null cursor has no row to re-fetch it from: the write itself ran
    }

    #[tokio::test]
    async fn test_unlink_except_rejects_used_attributes() {
        let env = test_env();
        let recs = attribute(
            &env,
            1,
            vals! {"number_related_products": 1, "display_name": "Color"},
        )
        .await;
        let err = fn_of("_unlink_except_used_on_product")(&recs, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap_err();
        assert!(
            format!("{err}").contains("You cannot delete the attribute Color"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn test_action_archive_rejects_used_attributes() {
        let env = test_env();
        let recs = attribute(&env, 1, vals! {"number_related_products": 1}).await;
        let err = recs.call("action_archive", &[], &Object::new()).await.unwrap_err();
        assert!(
            format!("{err}").contains("You cannot archive this attribute"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn test_action_open_product_template_attribute_lines() {
        let env = test_env();
        let recs = attribute(&env, 7, vals! {}).await;
        let action = super::super::ret_value(
            fn_of("action_open_product_template_attribute_lines")(&recs, &[], &Object::new(), &mut no_ctx())
                .await
                .unwrap(),
            "action",
        )
        .unwrap();
        let object = action.as_object().unwrap();
        assert_eq!(object.get("res_model"), Some(&v!("product.template.attribute.line")));
        assert_eq!(object.get("view_mode"), Some(&v!("list,form")));
        assert_eq!(
            object.get("domain"),
            Some(&v!([v!(["attribute_id", "=", 7]), v!(["product_tmpl_id.active", "=", true])]))
        );
    }

    #[tokio::test]
    async fn test_without_no_variant_attributes_filters() {
        let env = test_env();
        let first = attribute(&env, 1, vals! {"create_variant": "always"}).await;
        let second = env.model("product.attribute").browse(vec![Id::Db(2)]);
        second.update_cache(vals! {"create_variant": "no_variant"}, false).await.unwrap();
        let both = first.union_one(&second).unwrap();
        let filtered = super::super::ret_records(
            fn_of("_without_no_variant_attributes")(&both, &[], &Object::new(), &mut no_ctx()).await.unwrap(),
            "_without_no_variant_attributes",
        )
        .unwrap();
        assert_eq!(filtered.ids(), &[Id::Db(1)]);
    }

    /// A fresh `MethodCtx` positioned on a single-method chain: enough for the
    /// method bodies that never call `super()`.
    fn no_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }
}
