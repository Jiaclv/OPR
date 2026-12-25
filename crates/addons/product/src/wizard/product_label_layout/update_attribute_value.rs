//! Port of `odoo/addons/product/wizard/update_product_attribute_value.py`
//! (unit product-wiz-product_label_layout): `UpdateProductAttributeValue` —
//! the wizard adding an attribute value to the existing products or updating
//! its extra price on them.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `class UpdateProductAttributeValue(models.TransientModel)`
/// (update_product_attribute_value.py:7).
pub struct UpdateProductAttributeValue;

impl ModelDef for UpdateProductAttributeValue {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("update.product.attribute.value")       // _name
            .description("Update product attribute value")      // _description
            .transient()                                        // models.TransientModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("attribute_value_id", "product.attribute.value").required(true),
            FieldDef::selection(
                "mode",
                SelectionSpec::Static(vec![
                    ("add".into(), "Add to existing products".into()),
                    ("update_extra_price".into(), "Update the extra price on existing products".into()),
                ]),
            ),
            FieldDef::char("message").compute("_compute_message"),
            FieldDef::integer("product_count").compute("_compute_product_count"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('product_count', 'mode', 'attribute_value_id')
            Method::new("_compute_message", _compute_message)
                .depends(&["product_count", "mode", "attribute_value_id"]),
            // @api.depends('mode')
            Method::new("_compute_product_count", _compute_product_count).depends(&["mode"]),
            Method::new("action_confirm", action_confirm),
            Method::new("_add_value_to_existing_attribute_lines", _add_value_to_existing_attribute_lines),
            Method::new(
                "_update_extra_price_on_existing_products",
                _update_extra_price_on_existing_products,
            ),
        ]
    }
}

method! {
    /// `_compute_message(self)` (update_product_attribute_value.py:23),
    /// `@api.depends('product_count', 'mode', 'attribute_value_id')`.
    async fn _compute_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.message = ''` — the same empty message for every record
        for wizard in recs.iter() {
            wizard.set("message", v!("")).await?;
        }
        for wizard in recs.iter() {
            let mode = wizard.get("mode").await?.to_string();
            if mode == "add" {
                // Python: `wizard.message = _("You are about to add the value
                //          \"%(attribute_value)s\" to %(product_count)s products.",
                //          attribute_value=wizard.attribute_value_id.name,
                //          product_count=wizard.product_count)`
                let attribute_value = wizard.recs("attribute_value_id").await?.get("name").await?.to_string();
                let product_count = wizard.get("product_count").await?.to_string();
                wizard
                    .set(
                        "message",
                        Value::from(format!(
                            "You are about to add the value \"{attribute_value}\" to \
                             {product_count} products."
                        )),
                    )
                    .await?;
            } else if mode == "update_extra_price" {
                // Python: `wizard.message = _("You are about to update the extra price of
                //          %s products.", wizard.product_count)`
                let product_count = wizard.get("product_count").await?.to_string();
                wizard
                    .set(
                        "message",
                        Value::from(format!(
                            "You are about to update the extra price of {product_count} products."
                        )),
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_count(self)` (update_product_attribute_value.py:39),
    /// `@api.depends('mode')`.
    async fn _compute_product_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.product_count = 0`
        for wizard in recs.iter() {
            wizard.set("product_count", v!(0)).await?;
        }
        // Python: `ProductTemplate = self.env['product.template']`
        let product_template = recs.model("product.template");
        for wizard in recs.iter() {
            let mode = wizard.get("mode").await?.to_string();
            if mode == "add" {
                // Python: `wizard.product_count = ProductTemplate.search_count([
                //          ('attribute_line_ids.attribute_id', '=',
                //           wizard.attribute_value_id.attribute_id.id)])`
                let attribute_id = wizard.recs("attribute_value_id").await?.recs("attribute_id").await?;
                let attribute_id_value = attribute_id.id()?.to_value();
                let count = product_template
                    .search_count(&v!([v!(["attribute_line_ids.attribute_id", "=", attribute_id_value])]), None)
                    .await?;
                wizard.set("product_count", Value::Int(count)).await?;
            } else if mode == "update_extra_price" {
                // Python: `wizard.product_count = ProductTemplate.search_count([
                //          ('attribute_line_ids.value_ids', '=', wizard.attribute_value_id.id)])`
                let value_id = wizard.recs("attribute_value_id").await?.id()?.to_value();
                let count = product_template
                    .search_count(&v!([v!(["attribute_line_ids.value_ids", "=", value_id])]), None)
                    .await?;
                wizard.set("product_count", Value::Int(count)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_confirm(self)` (update_product_attribute_value.py:52).
    async fn action_confirm(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let mode = recs.get("mode").await?.to_string();
        if mode == "add" {
            // Python: `self._add_value_to_existing_attribute_lines()`
            recs.call("_add_value_to_existing_attribute_lines", &[], &Object::new()).await?;
        } else if mode == "update_extra_price" {
            // Python: `self._update_extra_price_on_existing_products()`
            recs.call("_update_extra_price_on_existing_products", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

/// The `('product_tmpl_id.company_id', 'in', self.env.companies.ids + [False])`
/// domain leaf shared by the two actions: the products of the current
/// companies only (and the ones without a company). Python appends the
/// literal `False` to the id list, which matches the company-less templates.
async fn companies_domain_leaf(recs: &Records) -> OdooResult<Value> {
    let companies = recs.env().companies().await?;
    let mut ids: Vec<Value> = companies.int_ids()?.iter().map(|id| Value::Int(*id)).collect();
    ids.push(Value::Bool(false));
    Ok(Value::from_vec(vec![
        Value::from("product_tmpl_id.company_id"),
        Value::from("in"),
        Value::from_vec(ids),
    ]))
}

method! {
    /// `_add_value_to_existing_attribute_lines(self)`
    /// (update_product_attribute_value.py:59).
    async fn _add_value_to_existing_attribute_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `ptals = self.env['product.template.attribute.line'].search([
        //          ('attribute_id', '=', self.attribute_value_id.attribute_id.id),
        //          # Make sure we do not impact products belonging to other companies
        //          ('product_tmpl_id.company_id', 'in', self.env.companies.ids + [False])])`
        let attribute_id = recs.recs("attribute_value_id").await?.recs("attribute_id").await?;
        let attribute_id_value = attribute_id.id()?.to_value();
        let domain = vec![
            v!(["attribute_id", "=", attribute_id_value]),
            companies_domain_leaf(recs).await?,
        ];
        let ptals = recs
            .model("product.template.attribute.line")
            .search(&Value::from_vec(domain), 0, None, None)
            .await?;
        // Python: `ptals.write({'value_ids': [Command.link(self.attribute_value_id.id)]})`
        let value_id = recs.recs("attribute_value_id").await?.id()?.to_value();
        ptals.write(vals! {"value_ids": v!([v!([4, value_id])])}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_update_extra_price_on_existing_products(self)`
    /// (update_product_attribute_value.py:67).
    async fn _update_extra_price_on_existing_products(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `ptavs = self.env['product.template.attribute.value'].search([
        //          ('product_attribute_value_id', '=', self.attribute_value_id.id),
        //          # Make sure we do not impact products belonging to other companies
        //          ('product_tmpl_id.company_id', 'in', self.env.companies.ids + [False])])`
        let value_id = recs.recs("attribute_value_id").await?.id()?.to_value();
        let domain = vec![
            v!(["product_attribute_value_id", "=", value_id]),
            companies_domain_leaf(recs).await?,
        ];
        let ptavs = recs
            .model("product.template.attribute.value")
            .search(&Value::from_vec(domain), 0, None, None)
            .await?;
        // Python: `ptavs.write({'price_extra': self.attribute_value_id.default_extra_price})`
        let price_extra = recs.recs("attribute_value_id").await?.get("default_extra_price").await?;
        ptavs.write(vals! {"price_extra": price_extra}).await?;
        Ok(Ret::None)
    }
}
