//! Port of `odoo/addons/product/models/product_uom.py` (unit
//! product-mdl-product_template_attribute_line): `ProductUom`
//! (`product.uom`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DefaultFn, FieldDef, IndexSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::records::Records;

/// `class ProductUom(models.Model)` (product_uom.py:8).
pub struct ProductUom;

/// `default=lambda self: self.env.company` (product_uom.py:16).
fn default_company_id() -> DefaultFn {
    Arc::new(|recs: &Records| {
        Box::pin(async move { recs.env().company().await?.get("id").await })
    })
}

impl ModelDef for ProductUom {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.uom") // _name
            .description("Link between products and their UoMs") // _description
            .rec_name("barcode") // _rec_name
            .sql_constraint(SqlConstraint::new(
                // `_barcode_uniq = models.Constraint(...)` — the port strips
                // the leading underscore, as Python's `__set_name__` does
                "barcode_uniq",
                "unique(barcode)",
                "A barcode can only be assigned to one packaging.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("uom_id", "uom.uom")
                .string("Unit")
                .required(true)
                .index(true)
                .ondelete("cascade"),
            FieldDef::many2one("product_id", "product.product")
                .string("Product")
                .required(true)
                .index(true)
                .ondelete("cascade"),
            FieldDef::char("barcode").index(IndexSpec::BTreeNotNull).required(true).copy(false),
            // Python: `default=lambda self: self.env.company`
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default(default_company_id()),
            // Python leaves the relation implicit for a non-stored m2m; the
            // setup clears relation/columns when the field is not stored
            FieldDef::many2many("allowed_uom_ids", "uom.uom", "", "", "").compute("_compute_allowed_uom_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.constrains('barcode')
            Method::new("_check_barcode_uniqueness", _check_barcode_uniqueness).constrains(&["barcode"]),
            // @api.depends('product_id')
            // @api.depends_context('active_model')
            Method::new("_compute_allowed_uom_ids", _compute_allowed_uom_ids)
                .depends(&["product_id"])
                .depends_context(&["active_model"]),
            Method::new("action_open_label_layout", action_open_label_layout),
        ]
    }
}

method! {
    /// `_check_barcode_uniqueness(self)` (product_uom.py:22),
    /// `@api.constrains('barcode')`: with GS1 nomenclature, products and
    /// packagings use the same pattern. Therefore, we need to ensure the
    /// uniqueness between products' barcodes and packagings' ones.
    pub async fn _check_barcode_uniqueness(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `domain = [('barcode', 'in', [b for b in self.mapped('barcode') if b])]`
        let barcodes = recs.mapped("barcode").await?.into_iter().filter(Value::is_truthy).collect::<Vec<_>>();
        let domain = v!([v!(["barcode", "in", Value::from_vec(barcodes)])]);
        // Python: `if self.env['product.product'].search_count(domain, limit=1):`
        let count = recs.model("product.product").search_count(&domain, Some(1)).await?;
        if count > 0 {
            return Err(OdooError::validation("A product already uses the barcode"));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_allowed_uom_ids(self)` (product_uom.py:31),
    /// `@api.depends('product_id')`, `@api.depends_context('active_model')`.
    pub async fn _compute_allowed_uom_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.env.context.get('active_model') == 'uom.uom':`
        if recs.env().context().get("active_model").and_then(Value::as_str) == Some("uom.uom") {
            let uom_ids = super::rec_ids_value(&recs.recs("uom_id").await?)?;
            recs.set("allowed_uom_ids", uom_ids).await?;
            return Ok(Ret::None);
        }
        for product_uom in recs.iter() {
            // Python: `product = product_uom.product_id`
            let product = product_uom.recs("product_id").await?;
            // Python: `seller_uom = product.seller_ids.filtered(
            //     lambda s: not s.product_id or s.product_id == product).uom_id`
            let seller_ids = product.recs("seller_ids").await?;
            let seller_uom = seller_ids
                .filtered(|s| {
                    let product = product.clone();
                    Box::pin(async move {
                        let seller_product = s.recs("product_id").await?;
                        Ok(seller_product.is_empty() || seller_product == product)
                    })
                })
                .await?
                .recs("uom_id")
                .await?;
            // Python: `product_uom.allowed_uom_ids = product._get_available_uoms() | seller_uom`
            let available_uoms = super::ret_records_or_ids(
                product.call("_get_available_uoms", &[], &Object::new()).await?,
                &product,
                "product.product._get_available_uoms",
            )?;
            let allowed = available_uoms.union_one(&seller_uom)?;
            product_uom.set("allowed_uom_ids", super::rec_ids_value(&allowed)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_open_label_layout(self)` (product_uom.py:42).
    pub async fn action_open_label_layout(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `packagings = self.mapped('uom_id')`
        let packagings = recs.mapped_recs("uom_id").await?;
        if packagings.len() != 1 {
            return Err(OdooError::user(
                "You can only print labels for packaging barcodes using the same packaging.",
            ));
        }
        // Python: `action = self.env['ir.actions.act_window']._for_xml_id(
        //     'product.action_open_label_layout')`
        let mut action = super::ret_object(
            recs.model("ir.actions.act_window")
                .call("_for_xml_id", &[v!("product.action_open_label_layout")], &Object::new())
                .await?,
            "ir.actions.act_window._for_xml_id",
        )?;
        // Python: `action['context'] = {'default_product_uom_ids': self.ids,
        //     'default_packaging_id': packagings.id}`
        action.insert(
            "context".to_string(),
            vals! {
                "default_product_uom_ids": super::rec_ids_value(recs)?,
                "default_packaging_id": packagings.get("id").await?,
            }
            .into(),
        );
        Ok(Ret::Value(Value::Object(action)))
    }
}
