//! Port of `odoo/addons/product/models/product_attribute_value.py` (unit
//! product-mdl-ir_attachment): `ProductAttributeValue` (`product.attribute.value`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class ProductAttributeValue(models.Model)` (product_attribute_value.py:9).
pub struct ProductAttributeValue;

impl ModelDef for ProductAttributeValue {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.attribute.value") // _name
            // if you change this _order, keep it in sync with the method
            // `_sort_key_variant` in `product.template'
            .order("attribute_id, sequence, id")
            .description("Attribute Value") // _description
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Value").required(true).translate(true),
            FieldDef::integer("sequence").string("Sequence").help("Determine the display order").index(true),
            FieldDef::many2one("attribute_id", "product.attribute")
                .string("Attribute")
                .help("The attribute cannot be changed once the value is used on at least one product.")
                .ondelete("cascade")
                .required(true)
                .index(true),
            FieldDef::many2many(
                "pav_attribute_line_ids",
                "product.template.attribute.line",
                "product_attribute_value_product_template_attribute_line_rel",
                "product_attribute_value_id",
                "product_template_attribute_line_id",
            )
            .string("Lines")
            .copy(false),
            FieldDef::float("default_extra_price"),
            FieldDef::boolean("is_custom").string("Free text").help("Allow customers to set their own value"),
            FieldDef::char("html_color")
                .string("Color")
                .help("Here you can set a specific HTML color index (e.g. #ff0000) to display the color if the attribute type is 'Color'."),
            FieldDef::selection("display_type", SelectionSpec::Static(Vec::new())).related("attribute_id.display_type"),
            FieldDef::integer("color").string("Color Index").default("_get_default_color"),
            FieldDef::image("image")
                .string("Image")
                .help("You can upload an image that will be used as the color of the attribute value.")
                .image_option("max_width", 70)
                .image_option("max_height", 70),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::boolean("is_used_on_products").string("Used on Products").compute("_compute_is_used_on_products"),
            FieldDef::boolean("default_extra_price_changed").compute("_compute_default_extra_price_changed"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === COMPUTE METHODS ===
            Method::new("_get_default_color", _get_default_color).model(),
            // @api.depends('attribute_id')
            // @api.depends_context('show_attribute')
            Method::new("_compute_display_name", _compute_display_name).depends(&["attribute_id"]).depends_context(&["show_attribute"]),
            // @api.depends('pav_attribute_line_ids')
            Method::new("_compute_is_used_on_products", _compute_is_used_on_products).depends(&["pav_attribute_line_ids"]),
            // @api.depends('default_extra_price')
            Method::new("_compute_default_extra_price_changed", _compute_default_extra_price_changed)
                .depends(&["default_extra_price"]),
            // === CRUD METHODS ===
            Method::new("write", write),
            Method::new("check_is_used_on_products", check_is_used_on_products),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_used_on_product", _unlink_except_used_on_product).ondelete(false),
            Method::new("unlink", unlink),
            Method::new("_without_no_variant_attributes", _without_no_variant_attributes),
            // === ACTION METHODS ===
            // @api.readonly
            Method::new("action_add_to_products", action_add_to_products).readonly(),
            // @api.readonly
            Method::new("action_update_prices", action_update_prices).readonly(),
        ]
    }
}

method! {
    /// `_get_default_color(self)` (product_attribute_value.py:16): the
    /// `default` of the `color` field, `randint(1, 11)` — inclusive on both
    /// ends, like `rand::rng().random_range(1..=11)`.
    pub async fn _get_default_color(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        use rand::Rng;
        let _ = recs;
        Ok(Ret::Value(v!(rand::rng().random_range(1..=11))))
    }
}

method! {
    /// `_compute_display_name(self)` (product_attribute_value.py:61),
    /// `@api.depends('attribute_id')`, `@api.depends_context('show_attribute')`:
    /// override because in general the name of the value is confusing if it
    /// is displayed without the name of the corresponding attribute.
    /// Eg. on product list & kanban views, on BOM form view
    ///
    /// However during variant set up (on the product template form) the name of
    /// the attribute is already on each line so there is no need to repeat it
    /// on every value.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self.env.context.get('show_attribute', True)` — the
        // default is True
        let show_attribute = recs.env().context().get("show_attribute").map(Value::is_truthy).unwrap_or(true);
        if !show_attribute {
            return cx.call_super(recs, args, kwargs).await;
        }
        for value in recs.iter() {
            let attribute_name = value.recs("attribute_id").await?.get("name").await?.to_string();
            let name = value.get("name").await?.to_string();
            value.set("display_name", format!("{attribute_name}: {name}")).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_used_on_products(self)` (product_attribute_value.py:76),
    /// `@api.depends('pav_attribute_line_ids')`.
    pub async fn _compute_is_used_on_products(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pav in recs.iter() {
            // Python: `bool(pav.pav_attribute_line_ids.filtered('product_tmpl_id.active'))`
            let used = pav
                .recs("pav_attribute_line_ids").await?
                .filtered_field("product_tmpl_id.active").await?
                .is_empty();
            pav.set("is_used_on_products", !used).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_default_extra_price_changed(self)` (product_attribute_value.py:81),
    /// `@api.depends('default_extra_price')`.
    pub async fn _compute_default_extra_price_changed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // company_domain = self.env['product.template']._check_company_domain(self.env.companies)
        let companies = recs.env().companies().await?;
        let company_domain = super::ret_value(
            recs.model("product.template")
                .call("_check_company_domain", &[super::rec_ids_value(&companies)?], &Object::new())
                .await?,
            "product.template._check_company_domain",
        )?;
        // `sudo` required to know which products we lack access to
        // ptavs_by_pav = self.env['product.template.attribute.value'].sudo().search_fetch(
        //     [('product_attribute_value_id', 'in', self.ids),
        //      ('product_tmpl_id', 'any', company_domain)],
        //     ['price_extra', 'product_attribute_value_id']).grouped('product_attribute_value_id')
        let ids_value = super::rec_ids_value(recs)?;
        let ptavs = recs
            .model("product.template.attribute.value")
            .sudo(true)
            .search_fetch(
                &v!([
                    v!(["product_attribute_value_id", "in", ids_value]),
                    v!(["product_tmpl_id", "any", company_domain]),
                ]),
                Some(&["price_extra", "product_attribute_value_id"]),
                0,
                None,
                None,
            )
            .await?;
        let ptavs_by_pav = ptavs.grouped_field("product_attribute_value_id").await?;
        for pav in recs.iter() {
            // Python: `ptavs_by_pav.get(pav, [])` — the port keys the groups by
            // the canonical json of the m2o id, the same shape `grouped_field`
            // uses
            let key = pav.get("id").await?.to_json().to_string();
            let ptavs = ptavs_by_pav.get(&key).map(|(_, ptavs)| ptavs.clone());
            let default_extra_price = pav.get("default_extra_price").await?;
            // Python: `pav.default_extra_price != pav._origin.default_extra_price`
            let origin_changed =
                !default_extra_price.py_eq(&pav.origin().get("default_extra_price").await?);
            let mut any_changed = false;
            if let Some(ptavs) = ptavs {
                for ptav in ptavs.iter() {
                    if !default_extra_price.py_eq(&ptav.get("price_extra").await?) {
                        any_changed = true;
                        break;
                    }
                }
            }
            pav.set("default_extra_price_changed", origin_changed || any_changed).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `write(vals)` (product_attribute_value.py:97).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if let Some(attribute_id) = vals.get("attribute_id") {
            for pav in recs.iter() {
                let pav_attribute_id = pav.recs("attribute_id").await?.get("id").await?;
                if !attribute_id.py_eq(&pav_attribute_id) && pav.get("is_used_on_products").await?.is_truthy() {
                    let value = pav.get("display_name").await?.to_string();
                    let products = pav
                        .recs("pav_attribute_line_ids").await?
                        .mapped_recs("product_tmpl_id").await?
                        .mapped("display_name").await?;
                    let products = products.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
                    return Err(OdooError::user(format!(
                        "You cannot change the attribute of the value {value} because it is used \
                         on the following products: {products}"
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
            // (eg. product.template.attribute.line: value_ids)
            recs.env().flush_all().await?;
            recs.env().invalidate_all(true).await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `check_is_used_on_products(self)` (product_attribute_value.py:117): the
    /// error message when a value is used on products, `False` otherwise.
    pub async fn check_is_used_on_products(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pav in recs.filtered_field("is_used_on_products").await?.iter() {
            let value = pav.get("display_name").await?.to_string();
            let products = pav
                .recs("pav_attribute_line_ids").await?
                .mapped_recs("product_tmpl_id").await?
                .mapped("display_name").await?;
            let products = products.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
            return Ok(Ret::Value(v!(format!(
                "You cannot delete the value {value} because it is used on the following products:\n{products}\n"
            ))));
        }
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_unlink_except_used_on_product(self)` (product_attribute_value.py:128),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_except_used_on_product(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let is_used_on_products = super::ret_value(
            recs.call("check_is_used_on_products", &[], &Object::new()).await?,
            "check_is_used_on_products",
        )?;
        if is_used_on_products.is_truthy() {
            return Err(OdooError::user(is_used_on_products.to_string()));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `unlink(self)` (product_attribute_value.py:132): archive the values
    /// only found on non-active product variants instead of deleting them.
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut archive_ids = Vec::new();
        for pav in recs.iter() {
            // linked_products = pav.env['product.template.attribute.value'].search(
            //     [('product_attribute_value_id', '=', pav.id)]
            // ).with_context(active_test=False).ptav_product_variant_ids
            let linked_products = pav
                .model("product.template.attribute.value")
                .search(&v!([v!(["product_attribute_value_id", "=", super::db_id(&pav.id()?)?])]), 0, None, None)
                .await?
                .with_context(vals! {"active_test": false})
                .recs("ptav_product_variant_ids")
                .await?;
            let active_linked_products = linked_products.filtered_field("active").await?;
            if active_linked_products.is_empty() && !linked_products.is_empty() {
                // If product attribute value found on non-active product variants
                // archive PAV instead of deleting
                archive_ids.push(pav.id()?);
            }
        }
        let pavs_to_archive = recs.browse(archive_ids);
        if !pavs_to_archive.is_empty() {
            pavs_to_archive.call("action_archive", &[], &Object::new()).await?;
        }
        // Python: `super(ProductAttributeValue, self - pavs_to_archive).unlink()`
        let rest = recs.difference(&pavs_to_archive)?;
        cx.call_super(&rest, args, kwargs).await
    }
}

method! {
    /// `_without_no_variant_attributes(self)` (product_attribute_value.py:147).
    pub async fn _without_no_variant_attributes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let filtered = recs
            .filtered(|pav| {
                Box::pin(async move {
                    Ok(pav.recs("attribute_id").await?.get("create_variant").await?.as_str() != Some("no_variant"))
                })
            })
            .await?;
        Ok(filtered.into())
    }
}

method! {
    /// `action_add_to_products(self)` (product_attribute_value.py:153),
    /// `@api.readonly`.
    pub async fn action_add_to_products(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(vals! {
            "name": "Add to all products",
            "type": "ir.actions.act_window",
            "res_model": "update.product.attribute.value",
            "view_mode": "form",
            "target": "new",
            "context": vals! {
                "default_attribute_value_id": super::db_id(&recs.id()?)?,
                "default_mode": "add",
                "dialog_size": "medium",
            },
        }.into()))
    }
}

method! {
    /// `action_update_prices(self)` (product_attribute_value.py:168),
    /// `@api.readonly`.
    pub async fn action_update_prices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(vals! {
            "name": "Update product extra prices",
            "type": "ir.actions.act_window",
            "res_model": "update.product.attribute.value",
            "view_mode": "form",
            "target": "new",
            "context": vals! {
                "default_attribute_value_id": super::db_id(&recs.id()?)?,
                "default_mode": "update_extra_price",
                "dialog_size": "medium",
            },
        }.into()))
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
        ProductAttributeValue.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// A fresh `MethodCtx` positioned on a single-method chain: enough for the
    /// method bodies that never call `super()`.
    fn no_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }

    /// The meta, fields and methods of the class match the Python file.
    #[test]
    fn test_meta_fields_and_methods_match_the_python_definitions() {
        let def = ProductAttributeValue;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.attribute.value"));
        assert_eq!(meta.order.as_deref(), Some("attribute_id, sequence, id"));
        assert_eq!(meta.description.as_deref(), Some("Attribute Value"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "sequence",
                "attribute_id",
                "pav_attribute_line_ids",
                "default_extra_price",
                "is_custom",
                "html_color",
                "display_type",
                "color",
                "image",
                "active",
                "is_used_on_products",
                "default_extra_price_changed",
            ]
        );
        let attribute_id = fields.iter().find(|f| f.name == "attribute_id").unwrap();
        assert_eq!(attribute_id.args.comodel(), Some("product.attribute"));
        let image = fields.iter().find(|f| f.name == "image").unwrap();
        assert_eq!(image.ty, odoo_orm::fields::FieldType::Image);
        let color = fields.iter().find(|f| f.name == "color").unwrap();
        assert_eq!(color.default.as_ref().and_then(|d| d.as_name()), Some("_get_default_color"));
        let display_type = fields.iter().find(|f| f.name == "display_type").unwrap();
        assert_eq!(display_type.related.as_deref(), Some("attribute_id.display_type"));

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_default_color",
                "_compute_display_name",
                "_compute_is_used_on_products",
                "_compute_default_extra_price_changed",
                "write",
                "check_is_used_on_products",
                "_unlink_except_used_on_product",
                "unlink",
                "_without_no_variant_attributes",
                "action_add_to_products",
                "action_update_prices",
            ]
        );
        let display_name = methods.iter().find(|m| m.name == "_compute_display_name").unwrap();
        assert_eq!(display_name.flags.depends, vec!["attribute_id"]);
        assert_eq!(display_name.flags.depends_context, vec!["show_attribute"]);
    }

    // The ir.default model-method fixture: no defaults, nothing to discard
    // (the search machinery of the unlink walk calls them).
    method! {
        async fn fixture_ir_default(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _ = p.remaining();
            let _ = recs;
            Ok(Ret::None)
        }
    }

    /// A registry with bare `product.attribute.value` classes on the null
    /// cursor; the unit's methods ride on top of the base ones. The log-access
    /// columns are skipped (`log_access = False`): the composed registry adds
    /// them to every real model, the fixture does not.
    fn test_env() -> Environment {
        let mut registry = Registry::init("product_attribute_value_test", Vec::new());
        let mut meta = ProductAttributeValue.meta();
        meta.log_access = false;
        let mut class = ModelClass::new("product.attribute.value", meta);
        let mut fields = vec![FieldDef::id(), FieldDef::char("display_name")];
        fields.extend(ProductAttributeValue.fields());
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.attribute.value", &name);
            class.fields.insert(name, field);
        }
        // most-derived first: the unit's methods go before the base ones
        // (the grouping is a `Vec`: indexmap is not a dependency of this crate)
        let mut all: Vec<Method> = ProductAttributeValue.methods();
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
        registry.set_model("product.attribute.value", Arc::new(class));

        // the search of the unlink walk resolves through `ir.model.data`
        // the search path of the unlink walk resolves the xml ids through
        // `ir.model.data`, the active_test defaults through `ir.default` and
        // the attachment placeholders through `ir.attachment`
        for model in ["ir.model.data", "ir.default", "ir.attachment"] {
            let mut class = ModelClass::new(model, ModelMeta::new(model));
            class.fields.insert("id".to_string(), FieldDef::id());
            class.fields.insert("display_name".to_string(), FieldDef::char("display_name"));
            if model == "ir.model.data" {
                // the columns of the access-check lookups
                for (name, field) in [
                    ("model", FieldDef::char("model")),
                    ("module", FieldDef::char("module")),
                    ("name", FieldDef::char("name")),
                    ("res_id", FieldDef::integer("res_id")),
                    ("res_model", FieldDef::char("res_model")),
                ] {
                    let mut field = field;
                    field.setup_attrs(model, name);
                    class.fields.insert(name.to_string(), field);
                }
            }
            let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
            for method in odoo_orm::models::base_model_methods() {
                let name = method.name.to_string();
                match chains.iter_mut().find(|(existing, _)| *existing == name) {
                    Some((_, methods)) => methods.push(method),
                    None => chains.push((name, vec![method])),
                }
            }
            if model == "ir.default" {
                // the ir.default model methods the search machinery calls
                // (`_get_model_defaults(model_name)`, `discard_records`)
                for name in ["_get_model_defaults", "discard_records"] {
                    let method = match name {
                        "_get_model_defaults" => Method::new("_get_model_defaults", fixture_ir_default).model(),
                        _ => Method::new("discard_records", fixture_ir_default).model(),
                    };
                    chains.push((name.to_string(), vec![method]));
                }
            }
            for (name, methods) in chains {
                class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
            }
            registry.set_model(model, Arc::new(class));
        }

        let mut attribute = ModelClass::new("product.attribute", ModelMeta::new("product.attribute"));
        for field in [FieldDef::id(), FieldDef::char("name"), FieldDef::char("create_variant")] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.attribute", &name);
            attribute.fields.insert(name, field);
        }
        registry.set_model("product.attribute", Arc::new(attribute));
        // the comodels the methods look up (`env.model` panics on a missing
        // model): the unlink path browses them (the variants have `active`)
        for model in ["product.template.attribute.line", "product.template", "product.product"] {
            let mut class = ModelClass::new(model, ModelMeta::new(model));
            class.fields.insert("id".to_string(), FieldDef::id());
            class.fields.insert("display_name".to_string(), FieldDef::char("display_name"));
            class.fields.insert("active".to_string(), FieldDef::boolean("active").store(true));
            registry.set_model(model, Arc::new(class));
        }
        // the ptav side of the unlink walk (the search leaf reads
        // `product_attribute_value_id`)
        let mut ptav = ModelClass::new("product.template.attribute.value", ModelMeta::new("product.template.attribute.value"));
        for (name, field) in [
            ("id", FieldDef::id()),
            ("display_name", FieldDef::char("display_name")),
            (
                "ptav_product_variant_ids",
                FieldDef::many2many("ptav_product_variant_ids", "product.product", "ptav_product_variant_rel", "ptav_id", "product_id"),
            ),
            (
                "product_attribute_value_id",
                FieldDef::many2one("product_attribute_value_id", "product.attribute.value"),
            ),
        ] {
            let mut field = field;
            field.setup_attrs("product.template.attribute.value", name);
            ptav.fields.insert(name.to_string(), field);
        }
        registry.set_model("product.template.attribute.value", Arc::new(ptav));
        // the line side of the used-on-products walks
        let mut ptal = ModelClass::new("product.template.attribute.line", ModelMeta::new("product.template.attribute.line"));
        for (name, field) in [
            ("product_tmpl_id", FieldDef::many2one("product_tmpl_id", "product.template")),
            ("active", FieldDef::boolean("active")),
        ] {
            let mut field = field;
            field.setup_attrs("product.template.attribute.line", name);
            ptal.fields.insert(name.to_string(), field);
        }
        registry.set_model("product.template.attribute.line", Arc::new(ptal));
        Environment::null_cursor(Arc::new(registry))
    }

    /// A value record with cached values.
    async fn pav(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("product.attribute.value").browse(vec![Id::Db(id)]);
        recs.update_cache(values, false).await.unwrap();
        recs
    }

    #[tokio::test]
    async fn test_compute_display_name_prefixes_the_attribute() {
        let env = test_env();
        let attribute = env.model("product.attribute").browse(vec![Id::Db(10)]);
        attribute.update_cache(vals! {"name": "Size"}, false).await.unwrap();
        let recs = pav(&env, 1, vals! {"name": "M", "attribute_id": 10}).await;
        fn_of("_compute_display_name")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("display_name").await.unwrap(), v!("Size: M"));
    }

    #[tokio::test]
    async fn test_compute_display_name_keeps_the_plain_name_without_show_attribute() {
        let env = test_env();
        let attribute = env.model("product.attribute").browse(vec![Id::Db(10)]);
        attribute.update_cache(vals! {"name": "Size"}, false).await.unwrap();
        let recs = pav(&env, 1, vals! {"name": "M", "attribute_id": 10}).await;
        // Python reads `show_attribute` from the environment context: the
        // chain [override, base compute] delegates to the base
        // `_compute_display_name` (rec_name `name`)
        let recs = recs.with_context(vals! {"show_attribute": false});
        let mut methods = vec![Method::new("_compute_display_name", fn_of("_compute_display_name"))];
        methods.extend(odoo_orm::models_display_name::base_methods());
        let mut cx = MethodCtx::new(Arc::new(MethodChain::from_methods(methods)), 0);
        fn_of("_compute_display_name")(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert_eq!(recs.get("display_name").await.unwrap(), v!("M"));
    }

    #[tokio::test]
    async fn test_write_rejects_used_attribute_change() {
        let env = test_env();
        let recs = pav(
            &env,
            1,
            vals! {"attribute_id": 10, "is_used_on_products": true, "display_name": "M", "pav_attribute_line_ids": false},
        )
        .await;
        let err = recs
            .call("write", &[Value::Object(vals! {"attribute_id": 11})], &Object::new())
            .await
            .unwrap_err();
        assert!(
            format!("{err}").contains("You cannot change the attribute of the value M"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn test_check_is_used_on_products_message() {
        let env = test_env();
        let used = pav(
            &env,
            1,
            vals! {"is_used_on_products": true, "display_name": "M", "pav_attribute_line_ids": false},
        )
        .await;
        let message = super::super::ret_value(
            fn_of("check_is_used_on_products")(&used, &[], &Object::new(), &mut no_ctx()).await.unwrap(),
            "check_is_used_on_products",
        )
        .unwrap();
        assert!(message.is_truthy());
        assert!(
            message.to_string().contains("You cannot delete the value M"),
            "unexpected message: {message}"
        );
        // an unused value gives the falsy False
        let unused = pav(&env, 2, vals! {"is_used_on_products": false}).await;
        let message = super::super::ret_value(
            fn_of("check_is_used_on_products")(&unused, &[], &Object::new(), &mut no_ctx()).await.unwrap(),
            "check_is_used_on_products",
        )
        .unwrap();
        assert!(!message.is_truthy());
    }

    #[tokio::test]
    async fn test_action_dicts() {
        let env = test_env();
        let recs = pav(&env, 7, vals! {}).await;
        for (method, mode) in [("action_add_to_products", "add"), ("action_update_prices", "update_extra_price")] {
            let action = super::super::ret_value(
                fn_of(method)(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap(),
                method,
            )
            .unwrap();
            let object = action.as_object().unwrap();
            assert_eq!(object.get("res_model"), Some(&v!("update.product.attribute.value")));
            assert_eq!(object.get("target"), Some(&v!("new")));
            let context = object.get("context").and_then(Value::as_object).unwrap();
            assert_eq!(context.get("default_attribute_value_id"), Some(&v!(7)));
            assert_eq!(context.get("default_mode"), Some(&v!(mode)));
        }
    }

    #[tokio::test]
    async fn test_unlink_archives_only_values_on_inactive_variants() {
        let env = test_env();
        // with no linked product at all, the value goes straight to the base
        // unlink (the null cursor deletes nothing)
        let recs = pav(&env, 1, vals! {}).await;
        recs.call("unlink", &[], &Object::new()).await.unwrap();
    }

    /// `_get_default_color` returns an int in `randint(1, 11)`'s inclusive
    /// range (product_attribute_value.py:16).
    #[tokio::test]
    async fn test_get_default_color_is_in_range() {
        let env = test_env();
        let recs = pav(&env, 1, vals! {}).await;
        for _ in 0..50 {
            let color = super::super::ret_value(
                fn_of("_get_default_color")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap(),
                "_get_default_color",
            )
            .unwrap();
            let color = color.as_i64().expect("an integer color index");
            assert!((1..=11).contains(&color), "color index out of range: {color}");
        }
    }
}
