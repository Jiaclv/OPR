//! Port of `odoo/addons/product/models/product_tag.py` (unit
//! product-mdl-product_supplierinfo): `ProductTag` — the tags of the product
//! templates and variants.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

use super::shared::rec_ids_value;

/// `class ProductTag(models.Model)` (product_tag.py:7).
pub struct ProductTag;

impl ModelDef for ProductTag {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.tag")                 // _name
            .description("Product Tag")                // _description
            .order("sequence, id")                     // _order
            // `_name_uniq = models.Constraint('unique (name)', 'Tag name already
            // exists!')` (product_tag.py:45) — the registry collects the meta
            // constraints as table objects.
            .sql_constraint(SqlConstraint::new("name_uniq", "unique (name)", "Tag name already exists!"))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true).translate(true),
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::char("color").string("Color").default(v!("#3C3C3C")),
            FieldDef::many2many(
                "product_template_ids",
                "product.template",
                "product_tag_product_template_rel",
                "product_tag_id",
                "product_template_id",
            )
            .string("Product Templates")
            .default("_get_default_template_id"),
            FieldDef::many2many(
                "product_product_ids",
                "product.product",
                "product_tag_product_product_rel",
                "product_tag_id",
                "product_product_id",
            )
            .string("Product Variants")
            .domain("[('attribute_line_ids', '!=', False), ('product_tmpl_id', 'not in', product_template_ids)]")
            .default("_get_default_variant_id"),
            FieldDef::many2many("product_ids", "product.product", "", "", "")
                .string("All Product Variants using this Tag")
                .compute("_compute_product_ids")
                .search("_search_product_ids"),
            FieldDef::boolean("visible_to_customers")
                .string("Visible to customers")
                .help("Whether the tag is displayed to customers.")
                .default(v!(true)),
            FieldDef::image("image")
                .string("Image")
                .image_option("max_width", 200)
                .image_option("max_height", 200),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // the `default=_get_default_template_id` / `default=_get_default_variant_id`
            Method::new("_get_default_template_id", _get_default_template_id).model(),
            Method::new("_get_default_variant_id", _get_default_variant_id).model(),
            // @api.depends('product_template_ids', 'product_product_ids')
            Method::new("_compute_product_ids", _compute_product_ids)
                .depends(&["product_template_ids", "product_product_ids"]),
            Method::new("_search_product_ids", _search_product_ids),
        ]
    }
}

method! {
    /// `_get_default_template_id(self)` (product_tag.py:12, the default of
    /// `product_template_ids`).
    async fn _get_default_template_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.env['product.template'].browse(self.env.context.get('product_template_id'))`
        let value = recs.env().context().get("product_template_id").cloned().unwrap_or(null);
        Ok(Ret::Records(recs.model("product.template").browse(super::shared::ids_of_value(&value))))
    }
}

method! {
    /// `_get_default_variant_id(self)` (product_tag.py:15, the default of
    /// `product_product_ids`).
    async fn _get_default_variant_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.env['product.product'].browse(self.env.context.get('product_variant_id'))`
        let value = recs.env().context().get("product_variant_id").cloned().unwrap_or(null);
        Ok(Ret::Records(recs.model("product.product").browse(super::shared::ids_of_value(&value))))
    }
}

method! {
    /// `_compute_product_ids(self)` (product_tag.py:51),
    /// `@api.depends('product_template_ids', 'product_product_ids')`.
    async fn _compute_product_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for tag in recs.iter() {
            // Python: `tag.product_ids = tag.product_template_ids.product_variant_ids
            //          | tag.product_product_ids`
            let variants = tag
                .recs("product_template_ids")
                .await?
                .recs("product_variant_ids")
                .await?
                .union_one(&tag.recs("product_product_ids").await?)?;
            tag.set("product_ids", rec_ids_value(&variants)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_product_ids(self, operator, operand)` (product_tag.py:55): the
    /// search implementation of the computed `product_ids` many2many.
    async fn _search_product_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
        // — the port keeps the shape of the guard; `NotImplemented` is no
        // Rust value, so it raises the internal error the domain machinery
        // would raise when the sentinel reaches it (see the status file).
        if odoo_orm::domains::operators::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal(
                "product.tag._search_product_ids does not support negative operators (Python returns NotImplemented)",
            ));
        }
        // Python: `return ['|', ('product_template_ids.product_variant_ids', operator,
        //          operand), ('product_product_ids', operator, operand)]`
        Ok(Ret::Value(Value::from_vec(vec![
            Value::from("|"),
            Value::from_vec(vec![
                Value::from("product_template_ids.product_variant_ids"),
                Value::from(operator.as_str()),
                operand.clone(),
            ]),
            Value::from_vec(vec![
                Value::from("product_product_ids"),
                Value::from(operator.as_str()),
                operand,
            ]),
        ])))
    }
}
