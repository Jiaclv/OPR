//! Port of the computed and inverse fields of
//! `odoo/addons/product/models/product_product.py` (unit
//! product-mdl-product_product): `price_extra`, `lst_price`, the images, the
//! `write_date` mirror, the pricelist rules, the quantities, the tags, the
//! base unit and the combination indices (product_product.py:29-385,
//! :536-534, :564-577, :633-656).

use odoo::prelude::*;
use odoo_orm::fields_binary::binary_content;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use crate::product_product::{rec_ids_value, ret_object, ret_value};

method! {
    /// `_compute_can_image_variant_1024_be_zoomed(self)` (product_product.py:214),
    /// `@api.depends('image_variant_1920', 'image_variant_1024')`.
    pub async fn _compute_can_image_variant_1024_be_zoomed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let image_variant_1920 = record.get("image_variant_1920").await?;
            let zoomed = if !image_variant_1920.is_truthy() {
                Value::Bool(false)
            } else {
                // Python: `is_image_size_above(record.image_variant_1920, record.image_variant_1024)`
                let image_variant_1024 = record.get("image_variant_1024").await?;
                let above = odoo_tools::image::is_image_size_above(
                    binary_content(&image_variant_1920).unwrap_or_default(),
                    binary_content(&image_variant_1024).unwrap_or_default(),
                )?;
                Value::from(above)
            };
            record.set("can_image_variant_1024_be_zoomed", zoomed).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_template_field(self, template_field, variant_field)`
    /// (product_product.py:218).
    pub async fn _set_template_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_field: String = p.get("template_field", String::new())?;
        let variant_field: String = p.get("variant_field", String::new())?;
        p.done()?;
        // read all values first: writing on a template invalidates the variants' cache
        let mut values = Vec::with_capacity(recs.len());
        for record in recs.iter() {
            let value = record.get(&template_field).await?;
            values.push((record, value));
        }
        for (record, value) in values {
            // We are trying to remove a field from the variant even though it is already
            // not set on the variant, remove it from the template instead.
            let variant_field_falsy = !record.get(&variant_field).await?.is_truthy();
            // We are trying to add a field to the variant, but the template field is
            // not set, write on the template instead.
            let template_field_falsy =
                !record.recs("product_tmpl_id").await?.get(&template_field).await?.is_truthy();
            // There is only one variant, always write on the template.
            let tmpl_id = record.recs("product_tmpl_id").await?.get("id").await?;
            let alone = recs
                .search_count(&v!([v!(["product_tmpl_id", "=", tmpl_id]), v!(["active", "=", true])]), None)
                .await?
                <= 1;
            if (!value.is_truthy() && variant_field_falsy) || (value.is_truthy() && template_field_falsy) || alone {
                record.set(&variant_field, Value::Bool(false)).await?;
                record.recs("product_tmpl_id").await?.set(&template_field, value).await?;
            } else {
                record.set(&variant_field, value).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_pricelist_rule_ids(self)` (product_product.py:241),
    /// `@api.depends('product_tmpl_id.pricelist_rule_ids')`.
    pub async fn _compute_pricelist_rule_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            if !product.get("id").await?.is_truthy() {
                product.set("pricelist_rule_ids", Value::Bool(false)).await?;
                continue;
            }
            // Python: `product.product_tmpl_id.pricelist_rule_ids.filtered(
            //     lambda rule: rule.product_id <= product)`
            let template_rules = product.recs("product_tmpl_id").await?.recs("pricelist_rule_ids").await?;
            let product_ref = product.clone();
            let rules = template_rules
                .filtered(|rule| {
                    let product = product_ref.clone();
                    Box::pin(async move {
                        let rule_product = rule.recs("product_id").await?;
                        Ok(matches!(
                            rule_product.py_cmp(&product)?,
                            Some(std::cmp::Ordering::Less) | Some(std::cmp::Ordering::Equal)
                        ))
                    })
                })
                .await?;
            product.set("pricelist_rule_ids", rec_ids_value(&rules)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_pricelist_rule_ids(self)` (product_product.py:250).
    pub async fn _inverse_pricelist_rule_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            let template = product.recs("product_tmpl_id").await?;
            // Python: `template.pricelist_rule_ids = (product.pricelist_rule_ids
            //     | template.pricelist_rule_ids.filtered(
            //         lambda rule: rule.product_id and rule.product_id != product))`
            // We have to manually keep the rules the current variant
            // wasn't aware of because they targeted other variants.
            let template_rules = template.recs("pricelist_rule_ids").await?;
            let product_ref = product.clone();
            let other_variant_rules = template_rules
                .filtered(|rule| {
                    let product = product_ref.clone();
                    Box::pin(async move {
                        let rule_product = rule.recs("product_id").await?;
                        Ok(!rule_product.is_empty() && rule_product != product)
                    })
                })
                .await?;
            let rules = product.recs("pricelist_rule_ids").await?.union_one(&other_variant_rules)?;
            template.set("pricelist_rule_ids", rec_ids_value(&rules)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_write_date(self)` (product_product.py:263),
    /// `@api.depends("product_tmpl_id.write_date")`.
    ///
    /// First, the purpose of this computation is to update a product's
    /// write_date whenever its template's write_date is updated. Indeed,
    /// when a template's image is modified, updating its products'
    /// write_date will invalidate the browser's cache for the products'
    /// image, which may be the same as the template's. This guarantees UI
    /// consistency.
    ///
    /// Second, the field 'write_date' is automatically updated by the
    /// framework when the product is modified. The recomputation of the
    /// field supplements that behavior to keep the product's write_date
    /// up-to-date with its template's write_date.
    ///
    /// Third, the framework normally prevents us from updating write_date
    /// because it is a "magic" field. However, the assignment inside the
    /// compute method is not subject to this restriction. It therefore
    /// works as intended :-)
    pub async fn _compute_write_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let now = recs.env().cr().now().await?;
        recs.fetch(Some(&["write_date"])).await?;
        for record in recs.iter() {
            if !record.get("id").await?.is_truthy() {
                // Python: `record.write_date = record._origin.write_date`
                let origin_write_date = record.origin().get("write_date").await?;
                record.set("write_date", origin_write_date).await?;
                continue;
            }
            // Python: `record.write_date = max(record.write_date or now,
            //     record.product_tmpl_id.write_date or now)`
            let own = record.get("write_date").await?;
            let own = if own.is_truthy() { own } else { Value::from(now) };
            let template = record.recs("product_tmpl_id").await?.get("write_date").await?;
            let template = if template.is_truthy() { template } else { Value::from(now) };
            let max = if own.py_cmp(&template) == Some(std::cmp::Ordering::Greater) { own } else { template };
            record.set("write_date", max).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_image_1920(self)` (product_product.py:292): get the image
    /// from the template if no image is set on the variant.
    pub async fn _compute_image_1920(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let variant = record.get("image_variant_1920").await?;
            let image = if variant.is_truthy() { variant } else { record.recs("product_tmpl_id").await?.get("image_1920").await? };
            record.set("image_1920", image).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_image_1920(self)` (product_product.py:297).
    pub async fn _set_image_1920(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._set_template_field('image_1920', 'image_variant_1920')`
        recs.call("_set_template_field", &[v!("image_1920"), v!("image_variant_1920")], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_image_1024(self)` (product_product.py:300): get the image
    /// from the template if no image is set on the variant.
    pub async fn _compute_image_1024(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let variant = record.get("image_variant_1024").await?;
            let image = if variant.is_truthy() { variant } else { record.recs("product_tmpl_id").await?.get("image_1024").await? };
            record.set("image_1024", image).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_image_512(self)` (product_product.py:305): get the image
    /// from the template if no image is set on the variant.
    pub async fn _compute_image_512(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let variant = record.get("image_variant_512").await?;
            let image = if variant.is_truthy() { variant } else { record.recs("product_tmpl_id").await?.get("image_512").await? };
            record.set("image_512", image).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_image_256(self)` (product_product.py:310): get the image
    /// from the template if no image is set on the variant.
    pub async fn _compute_image_256(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let variant = record.get("image_variant_256").await?;
            let image = if variant.is_truthy() { variant } else { record.recs("product_tmpl_id").await?.get("image_256").await? };
            record.set("image_256", image).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_image_128(self)` (product_product.py:315): get the image
    /// from the template if no image is set on the variant.
    pub async fn _compute_image_128(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let variant = record.get("image_variant_128").await?;
            let image = if variant.is_truthy() { variant } else { record.recs("product_tmpl_id").await?.get("image_128").await? };
            record.set("image_128", image).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_image_1024_be_zoomed(self)` (product_product.py:320):
    /// get the image from the template if no image is set on the variant.
    pub async fn _compute_can_image_1024_be_zoomed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // Python: `record.can_image_1024_be_zoomed =
            //     record.can_image_variant_1024_be_zoomed if record.image_variant_1920
            //     else record.product_tmpl_id.can_image_1024_be_zoomed`
            let zoomed = if record.get("image_variant_1920").await?.is_truthy() {
                record.get("can_image_variant_1024_be_zoomed").await?
            } else {
                record.recs("product_tmpl_id").await?.get("can_image_1024_be_zoomed").await?
            };
            record.set("can_image_1024_be_zoomed", zoomed).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_combination_indices(self)` (product_product.py:454),
    /// `@api.depends('product_template_attribute_value_ids')`.
    pub async fn _compute_combination_indices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            // Python: `product.combination_indices =
            //     product.product_template_attribute_value_ids._ids2str()`
            let indices = ret_value(
                product
                    .recs("product_template_attribute_value_ids")
                    .await?
                    .call("_ids2str", &[], &Object::new())
                    .await?,
                "product.template.attribute.value._ids2str",
            )?;
            product.set("combination_indices", indices).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_product_variant(self)` (product_product.py:458).
    pub async fn _compute_is_product_variant(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("is_product_variant", true).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_price_extra(self)` (product_product.py:462),
    /// `@api.depends("product_template_attribute_value_ids.price_extra")`.
    pub async fn _compute_product_price_extra(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            // Python: `product.price_extra =
            //     sum(product.product_template_attribute_value_ids.mapped('price_extra'))`
            let extras = product
                .recs("product_template_attribute_value_ids")
                .await?
                .mapped("price_extra")
                .await?;
            let sum = extras.iter().filter_map(Value::to_f64).sum::<f64>();
            product.set("price_extra", Value::from(sum)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_lst_price(self)` (product_product.py:466),
    /// `@api.depends('list_price', 'price_extra')` — `list_price` is
    /// delegated to the template (`_inherits`).
    pub async fn _compute_product_lst_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            let list_price = product.get("list_price").await?.to_f64().unwrap_or(0.0);
            let price_extra = product.get("price_extra").await?.to_f64().unwrap_or(0.0);
            product.set("lst_price", Value::from(list_price + price_extra)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_product_lst_price(self)` (product_product.py:471).
    pub async fn _inverse_product_lst_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            let template = product.recs("product_tmpl_id").await?;
            // Python: `if len(template.with_context(active_test=False).product_variant_ids) == 1
            //     and not template.has_configurable_attributes:`
            let variant_count = template
                .with_context(vals! {"active_test": false})
                .recs("product_variant_ids")
                .await?
                .len();
            let configurable = ret_value(
                template.call("has_configurable_attributes", &[], &Object::new()).await?,
                "product.template.has_configurable_attributes",
            )?;
            if variant_count == 1 && !configurable.is_truthy() {
                template.set("list_price", product.get("lst_price").await?).await?;
                product.invalidate_recordset(Some(&["list_price"]), true).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_code(self)` (product_product.py:479),
    /// `@api.depends_context('partner_id')`.
    pub async fn _compute_product_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `read_access = self.env['product.supplierinfo'].has_access('read')`
        let read_access = recs.model("product.supplierinfo").has_access("read").await?;
        let partner_id = recs.env().context().get("partner_id").cloned();
        for product in recs.iter() {
            product.set("code", product.get("default_code").await?).await?;
            if !read_access {
                continue;
            }
            // Python: `allowed_sellers = product.sudo().seller_ids.filtered(
            //     lambda s: not s.company_id or s.company_id in self.env.companies)`
            let companies = recs.env().companies().await?;
            let seller_ids = product.sudo(true).recs("seller_ids").await?;
            let allowed_sellers = seller_ids
                .filtered(|s| {
                    let companies = companies.clone();
                    Box::pin(async move {
                        let company = s.recs("company_id").await?;
                        Ok(company.is_empty() || companies.contains(&company)?)
                    })
                })
                .await?;
            for supplier_info in allowed_sellers.iter() {
                let Some(context_partner_id) = &partner_id else { continue };
                let info_partner = supplier_info.recs("partner_id").await?.get("id").await?;
                if !info_partner.py_eq(context_partner_id) {
                    continue;
                }
                let info_product = supplier_info.recs("product_id").await?;
                if !info_product.is_empty() && info_product != product {
                    // Supplier info specific for another variant.
                    continue;
                }
                let product_code = supplier_info.get("product_code").await?;
                let code = if product_code.is_truthy() { product_code } else { product.get("default_code").await? };
                product.set("code", code).await?;
                // Python: `if product == supplier_info.product_id: break` —
                // Supplier info specific for this variant.
                if !info_product.is_empty() && info_product == product {
                    break;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_partner_ref(self)` (product_product.py:498),
    /// `@api.depends_context('partner_id')`.
    pub async fn _compute_partner_ref(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let partner_id = recs.env().context().get("partner_id").cloned();
        for product in recs.iter() {
            let mut matched = false;
            for supplier_info in product.recs("seller_ids").await?.iter() {
                let Some(context_partner_id) = &partner_id else { continue };
                let info_partner = supplier_info.recs("partner_id").await?.get("id").await?;
                if !info_partner.py_eq(context_partner_id) {
                    continue;
                }
                // Python: `product_name = supplier_info.product_name or product.default_code
                //     or product.name`
                let info_name = supplier_info.get("product_name").await?;
                let product_name = if info_name.is_truthy() {
                    info_name
                } else {
                    let default_code = product.get("default_code").await?;
                    if default_code.is_truthy() { default_code } else { product.get("name").await? }
                };
                // Python: `product.partner_ref =
                //     '%s%s' % (product.code and '[%s] ' % product.code or '', product_name)`
                let code = product.get("code").await?;
                let prefix = if code.is_truthy() { format!("[{}] ", code.to_string()) } else { String::new() };
                product.set("partner_ref", Value::from(format!("{prefix}{}", product_name.to_string()))).await?;
                matched = true;
                break;
            }
            if !matched {
                // Python: the `else` of the `for` — no matching supplier
                let display_name = product.get("display_name").await?;
                product.set("partner_ref", display_name).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_quantities(self)` (product_product.py:509),
    /// `@api.depends_context('to_date')`: simple per company compute
    /// overriden by Stock._compute_quantities.
    pub async fn _compute_quantities(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("virtual_available", 0).await?;
        recs.set("incoming_qty", 0).await?;
        recs.set("outgoing_qty", 0).await?;
        recs.set("free_qty", 0).await?;
        // Python: `products = self.filtered(lambda p: p.type != 'service' and p.is_storable)`
        let products = recs
            .filtered(|p| {
                Box::pin(async move {
                    Ok(p.get("type").await?.as_str() != Some("service") && p.get("is_storable").await?.is_truthy())
                })
            })
            .await?;
        // Python: `forecasted = products._compute_forecasted_without_stock()` —
        // the `{id: {field: value}}` dict crosses as an object keyed by the
        // decimal id
        let forecasted = ret_object(
            products.call("_compute_forecasted_without_stock", &[], &Object::new()).await?,
            "product.product._compute_forecasted_without_stock",
        )?;
        for product in products.iter() {
            // Python: `forecasted.get(product.id)` — the id (a database id, or
            // a new-id object on records under construction); the port keys
            // the dict with the canonical json of the id value
            let id = product.get("id").await?;
            let Some(vals) = forecasted.get(&id.to_json().to_string()).and_then(Value::as_object) else {
                continue;
            };
            if let Some(virtual_available) = vals.get("virtual_available") {
                product.set("virtual_available", virtual_available.clone()).await?;
            }
            if let Some(incoming_qty) = vals.get("incoming_qty") {
                product.set("incoming_qty", incoming_qty.clone()).await?;
            }
            let outgoing = vals.get("outgoing_qty").and_then(Value::to_f64).unwrap_or(0.0);
            if vals.get("outgoing_qty").is_some() {
                product.set("outgoing_qty", Value::from(outgoing)).await?;
            }
            // Python: `product.free_qty = max(0, product.qty_available - vals['outgoing_qty'])`
            let qty_available = product.get("qty_available").await?.to_f64().unwrap_or(0.0);
            product.set("free_qty", Value::from((qty_available - outgoing).max(0.0))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_forecasted_without_stock(self)` (product_product.py:527):
    /// Forecast = qty_available + qty purchased not received - qty sold not
    /// delivered.
    pub async fn _compute_forecasted_without_stock(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `forecast = defaultdict(dict)` — the port returns the same
        // shape, the object `{id: {field: value}}` the dynamic calls carry
        let mut forecast = Object::new();
        for product in recs.iter() {
            let id = product.get("id").await?;
            let qty_available = product.get("qty_available").await?;
            forecast.insert(
                id.to_json().to_string(),
                vals! {
                    "virtual_available": qty_available,
                    "incoming_qty": 0,
                    "outgoing_qty": 0,
                }
                .into(),
            );
        }
        Ok(Ret::Value(Value::Object(forecast)))
    }
}

method! {
    /// `_update_standard_price(self, extra_value=None, extra_quantity=None)`
    /// (product_product.py:536): simple moving average update, overriden by
    /// Stock._update_standard_price.
    pub async fn _update_standard_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let extra_value: Option<Value> = p.opt("extra_value")?;
        let extra_quantity: Option<Value> = p.opt("extra_quantity")?;
        p.done()?;
        let (Some(extra_value), Some(extra_quantity)) = (extra_value, extra_quantity) else {
            return Ok(Ret::None);
        };
        let extra_value = extra_value.to_f64().unwrap_or(0.0);
        let extra_quantity = extra_quantity.to_f64().unwrap_or(0.0);
        for product in recs.iter() {
            // Python: `if product.uom_id.is_zero(extra_quantity): continue`
            let uom = product.recs("uom_id").await?;
            if ret_value(uom.call("is_zero", &[Value::from(extra_quantity)], &Object::new()).await?, "uom.uom.is_zero")?
                .is_truthy()
            {
                continue;
            }
            let old_qty = product.get("qty_available").await?.to_f64().unwrap_or(0.0);
            let old_cost = product.get("standard_price").await?.to_f64().unwrap_or(0.0);
            let new_qty = old_qty + extra_quantity;
            // Python: `if product.uom_id.compare(old_qty, 0.0) <= 0:`
            let compared = ret_value(
                uom.call("compare", &[Value::from(old_qty), Value::from(0.0)], &Object::new()).await?,
                "uom.uom.compare",
            )?
            .to_f64()
            .unwrap_or(0.0);
            if compared <= 0.0 {
                product.sudo(true).set("standard_price", Value::from(extra_value / extra_quantity)).await?;
            } else if !ret_value(
                uom.call("is_zero", &[Value::from(new_qty)], &Object::new()).await?,
                "uom.uom.is_zero",
            )?
            .is_truthy()
            {
                product
                    .sudo(true)
                    .set("standard_price", Value::from((old_qty * old_cost + extra_value) / new_qty))
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_document_count(self)` (product_product.py:564).
    pub async fn _compute_product_document_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            // Python: `product.env['product.document'].search_count(Domain.OR([
            //     Domain.AND([Domain('res_model', '=', 'product.product'),
            //                  Domain('res_id', 'in', product.ids)]),
            //     Domain.AND([Domain('res_model', '=', 'product.template'),
            //                  Domain('res_id', 'in', product.product_tmpl_id.ids)])]))`
            let product_ids = rec_ids_value(&product)?;
            let template_ids = rec_ids_value(&product.recs("product_tmpl_id").await?)?;
            let domain = odoo_orm::domains::Domain::or_all(vec![
                odoo_orm::domains::Domain::and_all(vec![
                    odoo_orm::domains::Domain::condition("res_model", "=", v!("product.product")),
                    odoo_orm::domains::Domain::condition("res_id", "in", product_ids),
                ]),
                odoo_orm::domains::Domain::and_all(vec![
                    odoo_orm::domains::Domain::condition("res_model", "=", v!("product.template")),
                    odoo_orm::domains::Domain::condition("res_id", "in", template_ids),
                ]),
            ]);
            let count = product
                .model("product.document")
                .search_count(&Value::from_vec(domain.iter_legacy()), None)
                .await?;
            product.set("product_document_count", Value::Int(count)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_all_product_tag_ids(self)` (product_product.py:580),
    /// `@api.depends('product_tag_ids', 'additional_product_tag_ids')`.
    pub async fn _compute_all_product_tag_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `(self.product_tag_ids | self.additional_product_tag_ids).fetch(['sequence'])`
        let all_tags = recs
            .recs("product_tag_ids")
            .await?
            .union_one(&recs.recs("additional_product_tag_ids").await?)?;
        all_tags.fetch(Some(&["sequence"])).await?;
        for product in recs.iter() {
            // Python: `product.all_product_tag_ids =
            //     (product.product_tag_ids | product.additional_product_tag_ids).sorted('sequence')`
            let tags = product
                .recs("product_tag_ids")
                .await?
                .union_one(&product.recs("additional_product_tag_ids").await?)?;
            let sorted = tags.sorted(Some("sequence"), false).await?;
            product.set("all_product_tag_ids", rec_ids_value(&sorted)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_base_unit_price(self, price)` (product_product.py:641).
    pub async fn _get_base_unit_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price: Value = p.get("price", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `return self.base_unit_count and price / self.base_unit_count`
        let count = recs.get("base_unit_count").await?;
        if !count.is_truthy() {
            return Ok(Ret::Value(count));
        }
        let price = price.to_f64().unwrap_or(0.0) / count.to_f64().unwrap_or(1.0);
        Ok(Ret::Value(Value::from(price)))
    }
}

method! {
    /// `_compute_base_unit_price(self)` (product_product.py:646),
    /// `@api.depends('lst_price', 'base_unit_count')`.
    pub async fn _compute_base_unit_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            if !product.get("id").await?.is_truthy() {
                product.set("base_unit_price", 0).await?;
            } else {
                let lst_price = product.get("lst_price").await?;
                let price = ret_value(
                    product.call("_get_base_unit_price", &[lst_price], &Object::new()).await?,
                    "product.product._get_base_unit_price",
                )?;
                product.set("base_unit_price", price).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_base_unit_name(self)` (product_product.py:654),
    /// `@api.depends('uom_name', 'base_unit_id')`.
    pub async fn _compute_base_unit_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            // Python: `product.base_unit_name = product.base_unit_id.name or product.uom_name`
            let base_unit_name = product.recs("base_unit_id").await?.get("name").await?;
            let name = if base_unit_name.is_truthy() {
                base_unit_name
            } else {
                product.get("uom_name").await?
            };
            product.set("base_unit_name", name).await?;
        }
        Ok(Ret::None)
    }
}

// The body of `_compute_import_attribute_values` (product_product.py:634)
// lives in `import_export.rs`, which owns the whole
// `import_attribute_values` machinery.
