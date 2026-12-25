//! Port of `odoo/addons/product/models/product_supplierinfo.py` (unit
//! product-mdl-product_supplierinfo): `ProductSupplierinfo` — the vendor
//! pricelist lines of a product, their computes (uom, prices, product
//! consistency), the date check and the create/write sanitizing.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use super::shared::{float_of, id_or_false, ids_of_value, rec_ids_value, ret_value};

/// `class ProductSupplierinfo(models.Model)` (product_supplierinfo.py:8): the
/// vendor pricelist lines of a product.
pub struct ProductSupplierinfo;

impl ModelDef for ProductSupplierinfo {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.supplierinfo")                 // _name
            .description("Supplier Pricelist")                  // _description
            .order("sequence, min_qty DESC, price, id")         // _order
            .rec_name("partner_id")                             // _rec_name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("partner_id", "res.partner")
                .string("Vendor")
                .ondelete("cascade")
                .required(true)
                .check_company(true),
            FieldDef::char("product_name")
                .string("Vendor Product Name")
                .help(
                    "This vendor's product name will be used when printing a request for \
                     quotation. Keep empty to use the internal one.",
                ),
            FieldDef::char("product_code")
                .string("Vendor Product Code")
                .help(
                    "This vendor's product code will be used when printing a request for \
                     quotation. Keep empty to use the internal one.",
                ),
            FieldDef::integer("sequence")
                .string("Sequence")
                .default(v!(1))
                .help("Assigns the priority to the list of product vendor."),
            FieldDef::many2one("uom_id", "uom.uom")
                .string("Unit")
                .compute("_compute_uom_id")
                .store(true)
                .readonly(false)
                .required(true)
                .precompute(true),
            FieldDef::float("min_qty")
                .string("Quantity")
                .default(v!(1.0))
                .required(true)
                .digits("Product Unit")
                .help(
                    "The quantity to purchase from this vendor to benefit from the unit price. \
                     If a vendor unit is set, quantity should be specified in this unit, \
                     otherwise it should be specified in the default unit of the product.",
                ),
            FieldDef::float("price")
                .string("Unit Price")
                .min_display_digits("Product Price")
                .default(v!(0.0))
                .help("The price to purchase a product"),
            FieldDef::float("price_discounted")
                .string("Discounted Price")
                .compute("_compute_price_discounted"),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default("_default_company_id")
                .index(true),
            FieldDef::many2one("currency_id", "res.currency")
                .string("Currency")
                .default("_default_currency_id")
                .required(true),
            FieldDef::date("date_start")
                .string("Start Date")
                .help("Start date for this vendor price"),
            FieldDef::date("date_end")
                .string("End Date")
                .help("End date for this vendor price"),
            FieldDef::many2one("product_id", "product.product")
                .string("Product Variant")
                .check_company(true)
                .domain("[('product_tmpl_id', '=', product_tmpl_id)] if product_tmpl_id else []")
                .compute("_compute_product_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .help("If not set, the vendor price will apply to all variants of this product."),
            FieldDef::many2one("product_tmpl_id", "product.template")
                .string("Product Template")
                .check_company(true)
                .compute("_compute_product_tmpl_id")
                .precompute(true)
                .store(true)
                .readonly(false)
                .required(true)
                .index(true)
                .ondelete("cascade"),
            FieldDef::integer("product_variant_count")
                .string("Variant Count")
                .related("product_tmpl_id.product_variant_count"),
            FieldDef::integer("delay")
                .string("Lead Time")
                .default(v!(1))
                .required(true)
                .help(
                    "Lead time in days between the confirmation of the purchase order and the \
                     receipt of the products in your warehouse. Used by the scheduler for \
                     automatic computation of the purchase order planning.",
                ),
            FieldDef::float("discount")
                .string("Discount (%)")
                .digits("Discount")
                .readonly(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('product_id', 'product_tmpl_id')
            Method::new("_compute_uom_id", _compute_uom_id).depends(&["product_id", "product_tmpl_id"]),
            // @api.depends('product_id', 'product_tmpl_id')
            Method::new("_compute_price", _compute_price).depends(&["product_id", "product_tmpl_id"]),
            // @api.depends('discount', 'price')
            Method::new("_compute_price_discounted", _compute_price_discounted)
                .depends(&["discount", "price"]),
            // @api.depends('product_id')
            Method::new("_compute_product_tmpl_id", _compute_product_tmpl_id).depends(&["product_id"]),
            // @api.depends('product_id', 'product_tmpl_id', 'product_variant_count')
            Method::new("_compute_product_id", _compute_product_id).depends(&[
                "product_id",
                "product_tmpl_id",
                "product_variant_count",
            ]),
            // @api.onchange('product_tmpl_id')
            Method::new("_onchange_product_tmpl_id", _onchange_product_tmpl_id)
                .onchange(&["product_tmpl_id"]),
            // @api.constrains('date_start', 'date_end')
            Method::new("_check_dates", _check_dates).constrains(&["date_start", "date_end"]),
            Method::new("_get_seller_info", _get_seller_info),
            // @api.model
            Method::new("get_import_templates", get_import_templates).model(),
            Method::new("_sanitize_vals", _sanitize_vals),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_get_filtered_supplier", _get_filtered_supplier),
            // the `default=lambda self: ...` field defaults
            Method::new("_default_company_id", _default_company_id).model(),
            Method::new("_default_currency_id", _default_currency_id).model(),
        ]
    }
}

method! {
    /// `_default_company_id(self)` (the `default=lambda self:
    /// self.env.company.id` of `company_id`).
    async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env.company.id`
        let company = recs.env().company().await?;
        Ok(Ret::Value(id_or_false(&company)?))
    }
}

method! {
    /// `_default_currency_id(self)` (the `default=lambda self:
    /// self.env.company.currency_id.id` of `currency_id`).
    async fn _default_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env.company.currency_id.id`
        let company = recs.env().company().await?;
        let currency = company.recs("currency_id").await?;
        Ok(Ret::Value(id_or_false(&currency)?))
    }
}

method! {
    /// `_compute_uom_id(self)` (product_supplierinfo.py:61),
    /// `@api.depends('product_id', 'product_tmpl_id')`.
    async fn _compute_uom_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for rec in recs.iter() {
            // Python: `if not rec.uom_id:`
            let uom = rec.recs("uom_id").await?;
            if uom.is_empty() {
                // Python: `rec.uom_id = rec.product_id.uom_id if rec.product_id
                //          else rec.product_tmpl_id.uom_id`
                let product = rec.recs("product_id").await?;
                let source = if product.is_empty() {
                    rec.recs("product_tmpl_id").await?.recs("uom_id").await?
                } else {
                    product.recs("uom_id").await?
                };
                rec.set("uom_id", id_or_false(&source)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_price(self)` (product_supplierinfo.py:67),
    /// `@api.depends('product_id', 'product_tmpl_id')`.
    async fn _compute_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for rec in recs.iter() {
            // Python: `rec.price = rec.product_id.standard_price if rec.product_id else
            //          rec.product_tmpl_id.standard_price if rec.product_tmpl_id else 0.0`
            let product = rec.recs("product_id").await?;
            let price = if !product.is_empty() {
                product.get("standard_price").await?
            } else {
                let template = rec.recs("product_tmpl_id").await?;
                if template.is_empty() {
                    v!(0.0)
                } else {
                    template.get("standard_price").await?
                }
            };
            rec.set("price", price).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_price_discounted(self)` (product_supplierinfo.py:72),
    /// `@api.depends('discount', 'price')`.
    async fn _compute_price_discounted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for rec in recs.iter() {
            // Python: `product_uom = (rec.product_id or rec.product_tmpl_id).uom_id`
            // — the `or` short-circuits: the template is only read when there
            // is no product
            let product = rec.recs("product_id").await?;
            let product_uom = if !product.is_empty() {
                product.recs("uom_id").await?
            } else {
                rec.recs("product_tmpl_id").await?.recs("uom_id").await?
            };
            // Python: `rec.price_discounted = rec.uom_id._compute_price(rec.price,
            //          product_uom) * (1 - rec.discount / 100)`
            let rec_uom = rec.recs("uom_id").await?;
            let price = rec.get("price").await?.to_f64().unwrap_or(0.0);
            let converted = ret_value(
                rec_uom
                    .call("_compute_price", &[Value::from(price), rec_ids_value(&product_uom)?], &Object::new())
                    .await?,
                "uom.uom._compute_price",
            )?;
            let discount = rec.get("discount").await?.to_f64().unwrap_or(0.0);
            let price_discounted = float_of(&converted) * (1.0 - discount / 100.0);
            rec.set("price_discounted", Value::from(price_discounted)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_tmpl_id(self)` (product_supplierinfo.py:78),
    /// `@api.depends('product_id')`.
    async fn _compute_product_tmpl_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for rec in recs.iter() {
            // Python: `if rec.product_id: rec.product_tmpl_id = rec.product_id.product_tmpl_id`
            let product = rec.recs("product_id").await?;
            if !product.is_empty() {
                let template = product.recs("product_tmpl_id").await?;
                rec.set("product_tmpl_id", id_or_false(&template)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_id(self)` (product_supplierinfo.py:84),
    /// `@api.depends('product_id', 'product_tmpl_id', 'product_variant_count')`.
    async fn _compute_product_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for rec in recs.iter() {
            // Python: `if self.env.get('default_product_id'): rec.product_id =
            //          self.env.get('default_product_id')` — `Environment` is a
            // Mapping of *model names*, so `env.get(key)` is the empty recordset
            // of the model `key` when it exists and `None` otherwise: the test
            // is always falsy for a context key. The port reproduces the same
            // (dead) shape through `try_model`.
            let default_product_id = recs.env().try_model("default_product_id").ok();
            if let Some(default_product_id) = default_product_id {
                if !default_product_id.is_empty() {
                    rec.set("product_id", rec_ids_value(&default_product_id)?).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_product_tmpl_id(self)` (product_supplierinfo.py:90),
    /// `@api.onchange('product_tmpl_id')`: clear product variant if it no
    /// longer matches the product template.
    async fn _onchange_product_tmpl_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.product_id and self.product_id not in
        //          self.product_tmpl_id.product_variant_ids: self.product_id = False`
        let product = recs.recs("product_id").await?;
        if !product.is_empty() {
            let variants = recs.recs("product_tmpl_id").await?.recs("product_variant_ids").await?;
            if !variants.contains(&product)? {
                recs.set("product_id", v!(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_dates(self)` (product_supplierinfo.py:96),
    /// `@api.constrains('date_start', 'date_end')`.
    async fn _check_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `invalid_suppliers = self.filtered(lambda r: r.date_end and r.date_start
        //          and r.date_end < r.date_start)`
        let invalid_suppliers = recs
            .filtered(|r| {
                Box::pin(async move {
                    let date_end = r.get("date_end").await?;
                    let date_start = r.get("date_start").await?;
                    // Python truthiness: both dates must be set, and ordered
                    Ok(date_end.is_truthy()
                        && date_start.is_truthy()
                        && date_end.py_cmp(&date_start) == Some(std::cmp::Ordering::Less))
                })
            })
            .await?;
        if !invalid_suppliers.is_empty() {
            // Python: `", ".join(invalid_suppliers.mapped('partner_id.name'))`
            let names = invalid_suppliers.recs("partner_id").await?.mapped("name").await?;
            let joined = names.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
            return Err(OdooError::validation(format!(
                "End date can't be earlier than the start date. Please check dates for vendor \
                 pricelist: {joined}"
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_seller_info(self)` (product_supplierinfo.py:103).
    async fn _get_seller_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self: return {}`
        if recs.is_empty() {
            return Ok(Ret::Value(v!({})));
        }
        recs.ensure_one()?;
        // the recordset entries of the dict cross the dynamic calls as ids
        Ok(Ret::Value(vals! {
            "supplierinfo": rec_ids_value(recs)?,
            "partner_id": id_or_false(&recs.recs("partner_id").await?)?,
            "price": recs.get("price").await?,
            "discount": recs.get("discount").await?,
            "price_discounted": recs.get("price_discounted").await?,
            "currency_id": id_or_false(&recs.recs("currency_id").await?)?,
            "uom_id": id_or_false(&recs.recs("uom_id").await?)?,
            "min_qty": recs.get("min_qty").await?,
            "delay": recs.get("delay").await?,
        }.into()))
    }
}

method! {
    /// `get_import_templates(self)` (product_supplierinfo.py:120), `@api.model`.
    async fn get_import_templates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!([v!({
            "label": "Template for Vendor Pricelists",
            "template": "/product/static/xls/product_supplierinfo.xls",
        })])))
    }
}

/// The body of `_sanitize_vals` (product_supplierinfo.py:126): sanitize vals
/// to sync product variant & template on read/write. The Python method
/// mutates the given vals dict in place; the port takes it by `&mut Object`
/// (the `create` / `write` overrides of this unit own their vals, and the
/// registered method form below documents the dynamic-call shape).
async fn sanitize_vals(recs: &Records, vals: &mut Object) -> OdooResult<()> {
    // Python: `if vals.get('product_id') and not vals.get('product_tmpl_id'):`
    let product_id = vals.get("product_id").cloned().unwrap_or(Value::Null);
    let has_template = vals.get("product_tmpl_id").is_some_and(|value| value.is_truthy());
    if product_id.is_truthy() && !has_template {
        // Python: `product = self.env['product.product'].browse(vals['product_id'])
        //          vals['product_tmpl_id'] = product.product_tmpl_id.id`
        let product = recs.model("product.product").browse(ids_of_value(&product_id));
        let template = product.recs("product_tmpl_id").await?;
        vals.insert("product_tmpl_id".to_string(), id_or_false(&template)?);
    }
    Ok(())
}

method! {
    /// `_sanitize_vals(self, vals)` (product_supplierinfo.py:126): sanitize
    /// vals to sync product variant & template on read/write.
    ///
    /// The Python method mutates the passed dict in place; through the calling
    /// convention a dict argument crosses as a copy, so the registered method
    /// returns the sanitized dict (see the status file; the `create`/`write`
    /// overrides use the `sanitize_vals` helper on their own vals).
    async fn _sanitize_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let mut vals = Object::from_value(&vals)?;
        sanitize_vals(recs, &mut vals).await?;
        Ok(Ret::Value(Value::Object(vals)))
    }
}

method! {
    /// `create(self, vals_list)` (product_supplierinfo.py:134),
    /// `@api.model_create_multi`.
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // Python: `for vals in vals_list: self._sanitize_vals(vals)`
        let mut sanitized = Vec::new();
        for vals in Vec::<Value>::from_value(&vals_list)? {
            let mut vals = Object::from_value(&vals)?;
            sanitize_vals(recs, &mut vals).await?;
            sanitized.push(Value::Object(vals));
        }
        // Python: `return super().create(vals_list)`
        cx.call_super(recs, &[Value::from_vec(sanitized)], kwargs).await
    }
}

method! {
    /// `write(self, vals)` (product_supplierinfo.py:139).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        // Python: `self._sanitize_vals(vals)`
        let mut vals = Object::from_value(&vals)?;
        sanitize_vals(recs, &mut vals).await?;
        // Python: `return super().write(vals)`
        cx.call_super(recs, &[Value::Object(vals)], kwargs).await
    }
}

method! {
    /// `_get_filtered_supplier(self, company_id, product_id, params=False)`
    /// (product_supplierinfo.py:143).
    async fn _get_filtered_supplier(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_id: Value = p.get("company_id", Value::Null)?;
        let product_id: Value = p.get("product_id", Value::Null)?;
        let params: Option<Value> = p.opt("params")?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_id));
        let product = recs.model("product.product").browse(ids_of_value(&product_id));
        let partner_model = recs.model("res.partner");
        let params_partner = params
            .as_ref()
            .and_then(|params| params.get("partner_id"))
            .cloned()
            .unwrap_or(Value::Null);
        let has_params = params.is_some();
        let filtered = recs
            .filtered(move |s| {
                let company = company.clone();
                let product = product.clone();
                let partner_model = partner_model.clone();
                let params_partner = params_partner.clone();
                Box::pin(async move {
                    // Python: `not s.company_id or s.company_id.id == company_id.id`
                    let s_company = s.recs("company_id").await?;
                    let company_match =
                        s_company.is_empty() || s_company.ids() == company.ids();
                    // Python: `s.partner_id.sudo().active and (not s.product_id or
                    //          s.product_id == product_id)`
                    let partner = s.recs("partner_id").await?;
                    let partner_active = partner.sudo(true).get("active").await?.is_truthy();
                    let s_product = s.recs("product_id").await?;
                    let product_match =
                        s_product.is_empty() || s_product.ids() == product.ids();
                    // Python: `not params or not params.get('partner_id') or
                    //          s.partner_id == params.get('partner_id')`
                    let params_match = !has_params
                        || !params_partner.is_truthy()
                        || partner.ids() == partner_model.browse(ids_of_value(&params_partner)).ids();
                    Ok(company_match && partner_active && product_match && params_match)
                })
            })
            .await?;
        Ok(Ret::Records(filtered))
    }
}

