//! Port of the sellers / price / uom tools of
//! `odoo/addons/product/models/product_product.py` (unit
//! product-mdl-product_product): `_get_placeholder_filename`,
//! `_prepare_sellers`, `_get_filtered_sellers`, `_select_seller`, the price
//! context helpers, `_price_compute`, the contextual price/discount and the
//! uom tools (product_product.py:325-332, :1271-1472).

use odoo::prelude::*;
use odoo_orm::fields_temporal::{date_context_today, datetime_now};
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use crate::product_product::{rec_ids_value, ret_records, ret_records_or_ids, ret_value};

method! {
    /// `_get_placeholder_filename(self, field)` (product_product.py:325).
    pub async fn _get_placeholder_filename(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        p.done()?;
        // Python: `image_fields = ['image_%s' % size for size in [1920, 1024, 512, 256, 128]]`
        let image_fields = ["image_1920", "image_1024", "image_512", "image_256", "image_128"];
        if image_fields.contains(&field.as_str()) {
            // Python: `return self._get_product_placeholder_filename()`
            return recs.call("_get_product_placeholder_filename", &[], &Object::new()).await;
        }
        // Python: `return super()._get_placeholder_filename(field)`
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_product_placeholder_filename(self)` (product_product.py:331).
    pub async fn _get_product_placeholder_filename(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.product_tmpl_id._get_product_placeholder_filename()`
        recs.recs("product_tmpl_id").await?.call("_get_product_placeholder_filename", &[], &Object::new()).await
    }
}

method! {
    /// `_prepare_sellers(self, params=False)` (product_product.py:1271).
    pub async fn _prepare_sellers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let params: Value = p.get("params", Value::Bool(false))?;
        p.done()?;
        // Python: `sellers = self.seller_ids._get_filtered_supplier(self.env.company, self, params)`
        let company = recs.env().company().await?;
        let sellers = ret_records(
            recs
                .recs("seller_ids")
                .await?
                .call(
                    "_get_filtered_supplier",
                    &[rec_ids_value(&company)?, rec_ids_value(recs)?, params],
                    &Object::new(),
                )
                .await?,
            "product.supplierinfo._get_filtered_supplier",
        )?;
        // Python: `return sellers.sorted(lambda s: (s.sequence, -s.min_qty, s.price, s.id))`
        let sorted = sellers
            .sorted_by(
                |s| async move {
                    let sequence = s.get("sequence").await?;
                    let min_qty = s.get("min_qty").await?.to_f64().unwrap_or(0.0);
                    let price = s.get("price").await?;
                    let id = s.get("id").await?;
                    Ok(v!([sequence, Value::from(-min_qty), price, id]))
                },
                false,
            )
            .await?;
        Ok(sorted.into())
    }
}

method! {
    /// `_get_filtered_sellers(self, partner_id=False, quantity=0.0, date=None,
    /// uom_id=False, params=False)` (product_product.py:1275).
    pub async fn _get_filtered_sellers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_id: Value = p.get("partner_id", Value::Bool(false))?;
        let quantity_value: Value = p.get("quantity", v!(0.0))?;
        let date: Option<Value> = p.opt("date")?;
        let uom_id: Value = p.get("uom_id", Value::Bool(false))?;
        let params: Value = p.get("params", Value::Bool(false))?;
        p.done()?;
        let quantity: Option<f64> = if quantity_value.is_null() { None } else { quantity_value.to_f64() };
        recs.ensure_one()?;
        // Python: `if not date: date = fields.Date.context_today(self)`
        let date = match date.filter(Value::is_truthy) {
            Some(date) => date,
            None => Value::Date(date_context_today(recs, None).await?),
        };
        // Python: `precision = self.env['decimal.precision'].precision_get('Product Unit')`
        let precision = ret_value(
            recs.model("decimal.precision")
                .call("precision_get", &[v!("Product Unit")], &Object::new())
                .await?,
            "decimal.precision.precision_get",
        )?
        .to_i64()
        .unwrap_or_default();
        // Python: `sellers_filtered = self._prepare_sellers(params)`
        let sellers_filtered = ret_records(
            recs.call("_prepare_sellers", &[params.clone()], &Object::new()).await?,
            "product.product._prepare_sellers",
        )?;
        // Python: `sellers = self.env['product.supplierinfo']`
        let mut sellers = recs.model("product.supplierinfo");
        for seller in sellers_filtered.iter() {
            // Set quantity in UoM of seller
            // Python: `quantity_uom_seller = quantity` — `None` stays `None`
            let mut quantity_uom_seller = quantity;
            let seller_uom = seller.recs("uom_id").await?;
            // Python: `if quantity_uom_seller and uom_id and uom_id != seller.uom_id:`
            let uom_recs = recs.env().model("uom.uom").browse(
                crate::product_product::db_ids_of_value(&uom_id).into_iter().map(Id::Db).collect::<Vec<_>>(),
            );
            if quantity_uom_seller.is_some_and(|q| q != 0.0) && uom_id.is_truthy() && uom_recs != seller_uom {
                // Python: `quantity_uom_seller = uom_id._compute_quantity(quantity_uom_seller, seller.uom_id)`
                let converted = ret_value(
                    uom_recs
                        .call(
                            "_compute_quantity",
                            &[Value::from(quantity_uom_seller.unwrap_or(0.0)), rec_ids_value(&seller_uom)?],
                            &Object::new(),
                        )
                        .await?,
                    "uom.uom._compute_quantity",
                )?;
                quantity_uom_seller = Some(converted.to_f64().unwrap_or(0.0));
            }
            // Python: `if seller.date_start and seller.date_start > date: continue`
            let date_start = seller.get("date_start").await?;
            if date_start.is_truthy() && date_start.py_cmp(&date) == Some(std::cmp::Ordering::Greater) {
                continue;
            }
            // Python: `if seller.date_end and seller.date_end < date: continue`
            let date_end = seller.get("date_end").await?;
            if date_end.is_truthy() && date_end.py_cmp(&date) == Some(std::cmp::Ordering::Less) {
                continue;
            }
            // Python: `if params and params.get('force_uom') and seller.uom_id != uom_id
            //     and seller.uom_id != self.uom_id: continue`
            let force_uom = params.as_object().map(|o| o.get("force_uom").map(Value::is_truthy).unwrap_or(false)).unwrap_or(false);
            let own_uom = recs.recs("uom_id").await?;
            if force_uom && seller_uom != uom_recs && seller_uom != own_uom {
                continue;
            }
            // Python: `if partner_id and seller.partner_id not in [partner_id, partner_id.parent_id]: continue`
            if partner_id.is_truthy() {
                let partner = recs.env().model("res.partner").browse(
                    crate::product_product::db_ids_of_value(&partner_id).into_iter().map(Id::Db).collect::<Vec<_>>(),
                );
                let parent = partner.recs("parent_id").await?;
                let seller_partner = seller.recs("partner_id").await?;
                if seller_partner != partner && seller_partner != parent {
                    continue;
                }
            }
            // Python: `if quantity is not None and float_compare(quantity_uom_seller, seller.min_qty,
            //     precision_digits=precision) == -1: continue`
            if let Some(quantity) = quantity_uom_seller {
                let min_qty = seller.get("min_qty").await?.to_f64().unwrap_or(0.0);
                if odoo_tools::float_utils::float_compare(quantity, min_qty, Some(precision), None)? == -1 {
                    continue;
                }
            }
            // Python: `if seller.product_id and seller.product_id != self: continue`
            let seller_product = seller.recs("product_id").await?;
            if !seller_product.is_empty() && seller_product != *recs {
                continue;
            }
            // Python: `sellers |= seller`
            sellers = sellers.concat_one(&seller)?;
        }
        Ok(sellers.into())
    }
}

method! {
    /// `_select_seller(self, partner_id=False, quantity=0.0, date=None,
    /// uom_id=False, ordered_by='price_discounted', params=False)`
    /// (product_product.py:1304).
    pub async fn _select_seller(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_id: Value = p.get("partner_id", Value::Bool(false))?;
        let quantity_value: Value = p.get("quantity", v!(0.0))?;
        let date: Option<Value> = p.opt("date")?;
        let uom_id: Value = p.get("uom_id", Value::Bool(false))?;
        let ordered_by: String = p.get("ordered_by", "price_discounted".to_string())?;
        let params: Value = p.get("params", Value::Bool(false))?;
        p.done()?;
        // Always sort by discounted price but another field can take the primacy through the `ordered_by` param.
        // Python: `sort_key = ('price_discounted', 'sequence', 'id')`
        let mut sort_key: Vec<String> = vec!["price_discounted".to_string(), "sequence".to_string(), "id".to_string()];
        if ordered_by != "price_discounted" {
            sort_key = vec![ordered_by, "price_discounted".to_string(), "sequence".to_string(), "id".to_string()];
        }
        // Python: the `sort_function` closure — the discounted price converted
        // to the company currency; the record's own currency and company
        let env_company = recs.env().company().await?;
        let sort_function = |record: Records| {
            let env_company = env_company.clone();
            let date = date.clone();
            let sort_key = sort_key.clone();
            async move {
                // Python: `record.currency_id._convert(record.price_discounted,
                //     record.env.company.currency_id, record.env.company, date, round=False)`
                let price_discounted = record.get("price_discounted").await?.to_f64().unwrap_or(0.0);
                let currency = record.recs("currency_id").await?;
                let company_currency = env_company.recs("currency_id").await?;
                let converted = ret_value(
                    currency
                        .call(
                            "_convert",
                            &[
                                Value::from(price_discounted),
                                rec_ids_value(&company_currency)?,
                                rec_ids_value(&env_company)?,
                                date.unwrap_or(Value::Bool(false)),
                            ],
                            &vals! {"round": false},
                        )
                        .await?,
                    "res.currency._convert",
                )?;
                let price_discounted = converted.to_f64().unwrap_or(price_discounted);
                // Python: `return [vals.get(key, record[key]) for key in sort_key]`
                let mut key = Vec::with_capacity(sort_key.len());
                for field in &sort_key {
                    let value = if field == "price_discounted" {
                        Value::from(price_discounted)
                    } else {
                        record.get(field).await?
                    };
                    key.push(value);
                }
                Ok(Value::from_vec(key))
            }
        };
        // Python: `sellers = self._get_filtered_sellers(partner_id=partner_id, quantity=quantity,
        //     date=date, uom_id=uom_id, params=params)`
        let sellers = ret_records(
            recs
                .call(
                    "_get_filtered_sellers",
                    &[],
                    &vals! {
                        "partner_id": partner_id,
                        "quantity": quantity_value,
                        "date": date.clone().unwrap_or(Value::Bool(false)),
                        "uom_id": uom_id,
                        "params": params,
                    },
                )
                .await?,
            "product.product._get_filtered_sellers",
        )?;
        // Python: `res = self.env['product.supplierinfo']
        //     for seller in sellers:
        //         if not res or res.partner_id == seller.partner_id: res |= seller`
        let mut res = recs.model("product.supplierinfo");
        for seller in sellers.iter() {
            if res.is_empty() || res.recs("partner_id").await? == seller.recs("partner_id").await? {
                res = res.concat_one(&seller)?;
            }
        }
        // Python: `return res.sorted(sort_function)[:1]._get_seller_info()`
        let sorted = res.sorted_by(sort_function, false).await?;
        let first = sorted.slice(0, Some(1));
        Ok(first.call("_get_seller_info", &[], &Object::new()).await?)
    }
}

method! {
    /// `_get_product_price_context(self, combination)` (product_product.py:1328).
    pub async fn _get_product_price_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination: Value = p.get("combination", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `no_variant_attributes_price_extra =
        //     self._get_no_variant_attributes_price_extra(combination)`
        let no_variant_attributes_price_extra = ret_value(
            recs.call("_get_no_variant_attributes_price_extra", &[combination], &Object::new()).await?,
            "product.product._get_no_variant_attributes_price_extra",
        )?
        .to_f64()
        .unwrap_or(0.0);
        // Python: `if no_variant_attributes_price_extra:`
        if no_variant_attributes_price_extra != 0.0 {
            return Ok(Ret::Value(vals! {
                "no_variant_attributes_price_extra": no_variant_attributes_price_extra,
            }
            .into()));
        }
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_get_no_variant_attributes_price_extra(self, combination)`
    /// (product_product.py:1339): it is possible that a no_variant attribute
    /// is still in a variant if the type of the attribute has been changed
    /// after creation.
    pub async fn _get_no_variant_attributes_price_extra(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination_value: Value = p.get("combination", Value::Null)?;
        p.done()?;
        // the combination of ptavs crosses the dynamic call as its ids
        let combination = recs
            .env()
            .model("product.template.attribute.value")
            .browse(
                crate::product_product::db_ids_of_value(&combination_value)
                    .into_iter()
                    .map(Id::Db)
                    .collect::<Vec<_>>(),
            );
        let own_ptavs = recs.recs("product_template_attribute_value_ids").await?;
        let template = recs.recs("product_tmpl_id").await?;
        // Python: `sum(ptav.price_extra for ptav in combination.filtered(
        //     lambda ptav: ptav.price_extra and ptav.product_tmpl_id == self.product_tmpl_id
        //     and ptav not in self.product_template_attribute_value_ids))`
        let filtered = combination
            .filtered(|ptav| {
                let template = template.clone();
                let own_ptavs = own_ptavs.clone();
                Box::pin(async move {
                    Ok(ptav.get("price_extra").await?.is_truthy()
                        && ptav.recs("product_tmpl_id").await? == template
                        && !own_ptavs.contains(ptav)?)
                })
            })
            .await?;
        let extras = filtered.mapped("price_extra").await?;
        Ok(Ret::Value(Value::from(extras.iter().filter_map(Value::to_f64).sum::<f64>())))
    }
}

method! {
    /// `_get_attributes_extra_price(self)` (product_product.py:1351).
    pub async fn _get_attributes_extra_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `price_extra = self.lst_price - self.list_price`
        let lst_price = recs.get("lst_price").await?.to_f64().unwrap_or(0.0);
        let list_price = recs.get("list_price").await?.to_f64().unwrap_or(0.0);
        let price_extra = lst_price - list_price;
        // Python: `return price_extra + self.env.context.get('no_variant_attributes_price_extra', 0)`
        let context_extra = recs
            .env()
            .context()
            .get("no_variant_attributes_price_extra")
            .and_then(Value::to_f64)
            .unwrap_or(0.0);
        Ok(Ret::Value(Value::from(price_extra + context_extra)))
    }
}

method! {
    /// `_price_compute(self, price_type, uom=None, currency=None, company=None,
    /// date=False)` (product_product.py:1356).
    pub async fn _price_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price_type: String = p.get("price_type", String::new())?;
        let uom: Value = p.get("uom", Value::Bool(false))?;
        let currency: Value = p.get("currency", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let date: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        // Python: `company = company or self.env.company`
        let company = if company_value.is_truthy() {
            recs.env().model("res.company").browse(
                crate::product_product::db_ids_of_value(&company_value).into_iter().map(Id::Db).collect::<Vec<_>>(),
            )
        } else {
            recs.env().company().await?
        };
        // Python: `self = self.with_company(company)`
        let mut self_recs = recs.with_company(&company).await?;
        if price_type == "standard_price" {
            // standard_price field can only be seen by users in base.group_user
            // Thus, in order to compute the sale price from the cost for users not in this group
            // We fetch the standard price as the superuser
            // Python: `self = self.sudo()`
            self_recs = self_recs.sudo(true);
        }
        // Python: `prices = dict.fromkeys(self.ids, 0.0)`
        let mut prices: std::collections::HashMap<i64, Value> = std::collections::HashMap::new();
        for product in self_recs.iter() {
            prices.insert(product.get("id").await?.as_i64().unwrap_or_default(), v!(0.0));
        }
        for product in self_recs.iter() {
            // Python: `price = product[price_type] or 0.0`
            let mut price = product.get(&price_type).await?;
            if !price.is_truthy() {
                price = v!(0.0);
            }
            let mut price = price.to_f64().unwrap_or(0.0);
            // Python: `price_currency = product.currency_id`
            let mut price_currency = product.recs("currency_id").await?;
            if price_type == "standard_price" {
                // Python: `price_currency = product.cost_currency_id`
                price_currency = product.recs("cost_currency_id").await?;
            } else if price_type == "list_price" {
                // Python: `price += product._get_attributes_extra_price()`
                let extra = ret_value(
                    product.call("_get_attributes_extra_price", &[], &Object::new()).await?,
                    "product.product._get_attributes_extra_price",
                )?;
                price += extra.to_f64().unwrap_or(0.0);
            }
            // Python: `if uom: price = product.uom_id._compute_price(price, uom)`
            if uom.is_truthy() {
                let product_uom = product.recs("uom_id").await?;
                price = ret_value(
                    product_uom.call("_compute_price", &[Value::from(price), uom.clone()], &Object::new()).await?,
                    "uom.uom._compute_price",
                )?
                .to_f64()
                .unwrap_or(0.0);
            }
            // Convert from current user company currency to asked one
            // This is right cause a field cannot be in more than one currency
            // Python: `if currency: price = price_currency._convert(price, currency, company, date=date)`
            if currency.is_truthy() {
                price = ret_value(
                    price_currency
                        .call(
                            "_convert",
                            &[Value::from(price), currency.clone(), rec_ids_value(&company)?],
                            &vals! {"date": date.clone()},
                        )
                        .await?,
                    "res.currency._convert",
                )?
                .to_f64()
                .unwrap_or(0.0);
            }
            // Python: `prices[product.id] = price`
            prices.insert(product.get("id").await?.as_i64().unwrap_or_default(), Value::from(price));
        }
        // the `{id: price}` dict crosses the dynamic calls as an object keyed
        // by the decimal id string
        let mut result = Object::new();
        for (id, price) in prices {
            result.insert(id.to_string(), price);
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `get_product_multiline_description_sale(self, with_display_name=True)`
    /// (product_product.py:1394): compute a multiline description of this
    /// product, in the context of sales (do not use for purchases or other
    /// display reasons that don't intend to use "description_sale"). It will
    /// often be used as the default description of a sale order line
    /// referencing this product.
    pub async fn get_product_multiline_description_sale(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let with_display_name: bool = p.get("with_display_name", true)?;
        p.done()?;
        // Python: `name = self.display_name if with_display_name else ""`
        let mut name = if with_display_name {
            recs.get("display_name").await?.to_string()
        } else {
            String::new()
        };
        // Python: `if self.description_sale: name += ('\n' if name else '') + self.description_sale`
        let description_sale = recs.get("description_sale").await?;
        if description_sale.is_truthy() {
            if !name.is_empty() {
                name.push('\n');
            }
            name.push_str(&description_sale.to_string());
        }
        Ok(Ret::Value(Value::from(name)))
    }
}

method! {
    /// `_is_variant_possible(self)` (product_product.py:1405): return whether
    /// the variant is possible based on its own combination, and optionally a
    /// parent combination.
    ///
    /// See `_is_combination_possible` for more information.
    ///
    /// :return: ẁhether the variant is possible based on its own combination
    /// :rtype: bool
    pub async fn _is_variant_possible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `return self.product_tmpl_id._is_combination_possible(
        //     self.product_template_attribute_value_ids, ignore_no_variant=True)`
        let combination = rec_ids_value(&recs.recs("product_template_attribute_value_ids").await?)?;
        ret_value(
            recs.recs("product_tmpl_id")
                .await?
                .call("_is_combination_possible", &[combination], &vals! {"ignore_no_variant": true})
                .await?,
            "product.template._is_combination_possible",
        )
        .map(Ret::Value)
    }
}

method! {
    /// `get_contextual_price(self)` (product_product.py:1420).
    pub async fn get_contextual_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._get_contextual_price()`
        recs.call("_get_contextual_price", &[], &Object::new()).await
    }
}

method! {
    /// `_get_contextual_price(self)` (product_product.py:1423).
    pub async fn _get_contextual_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // FIXME VFE this won't consider ptavs extra prices, since we rely on the template price
        // Python: `return self.product_tmpl_id._get_contextual_price(self)`
        recs.recs("product_tmpl_id")
            .await?
            .call("_get_contextual_price", &[rec_ids_value(recs)?], &Object::new())
            .await
    }
}

method! {
    /// `_get_contextual_discount(self)` (product_product.py:1428).
    pub async fn _get_contextual_discount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `pricelist = self.product_tmpl_id._get_contextual_pricelist()`
        let pricelist = ret_records_or_ids(
            recs.recs("product_tmpl_id").await?.call("_get_contextual_pricelist", &[], &Object::new()).await?,
            recs,
            "product.template._get_contextual_pricelist",
        )?;
        // Python: `if not pricelist: return 0.0` — No pricelist = no discount
        if pricelist.is_empty() {
            return Ok(Ret::Value(v!(0.0)));
        }
        // Python: `lst_price = self.currency_id._convert(self.lst_price,
        //     pricelist.currency_id, self.env.company, fields.Datetime.now(), round=False)`
        let lst_price_value = recs.get("lst_price").await?;
        let pricelist_currency = pricelist.recs("currency_id").await?;
        let company = recs.env().company().await?;
        let lst_price = ret_value(
            recs
                .recs("currency_id")
                .await?
                .call(
                    "_convert",
                    &[lst_price_value, rec_ids_value(&pricelist_currency)?, rec_ids_value(&company)?, Value::from(datetime_now())],
                    &vals! {"round": false},
                )
                .await?,
            "res.currency._convert",
        )?
        .to_f64()
        .unwrap_or(0.0);
        // Python: `if lst_price: return (lst_price - self._get_contextual_price()) / lst_price`
        if lst_price != 0.0 {
            let contextual_price = ret_value(
                recs.call("_get_contextual_price", &[], &Object::new()).await?,
                "product.product._get_contextual_price",
            )?
            .to_f64()
            .unwrap_or(0.0);
            return Ok(Ret::Value(Value::from((lst_price - contextual_price) / lst_price)));
        }
        Ok(Ret::Value(v!(0.0)))
    }
}

method! {
    /// `_update_uom(self, to_uom_id)` (product_product.py:1447): hook to
    /// handle an UoM modification. Avoid recomputation and just replace the
    /// many2one field on the impacted models.
    pub async fn _update_uom(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_has_multiple_uoms(self)` (product_product.py:1452).
    pub async fn _has_multiple_uoms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.type == 'combo': return False`
        if recs.get("type").await?.as_str() == Some("combo") {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // Python: `return len(self._get_available_uoms()) > 1`
        let uoms = ret_records_or_ids(
            recs.call("_get_available_uoms", &[], &Object::new()).await?,
            recs,
            "product.product._get_available_uoms",
        )?;
        Ok(Ret::Value(Value::from(uoms.len() > 1)))
    }
}

method! {
    /// `_get_available_uoms(self)` (product_product.py:1457).
    pub async fn _get_available_uoms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `res = self.product_tmpl_id._get_available_uoms()`
        let res = ret_records_or_ids(
            recs.recs("product_tmpl_id").await?.call("_get_available_uoms", &[], &Object::new()).await?,
            recs,
            "product.template._get_available_uoms",
        )?;
        // Python: `if self.env["res.groups"]._is_feature_enabled("uom.group_uom"):`
        let feature_enabled = ret_value(
            recs.model("res.groups")
                .call("_is_feature_enabled", &[v!("uom.group_uom")], &Object::new())
                .await?,
            "res.groups._is_feature_enabled",
        )?
        .is_truthy();
        if feature_enabled {
            // Multi-uom disabled, only main product uom matters.
            // Python: `return res | self.extra_uom_ids`
            let extra = recs.recs("extra_uom_ids").await?;
            return Ok(res.union_one(&extra)?.into());
        }
        Ok(res.into())
    }
}

method! {
    /// `_get_main_uom(self)` (product_product.py:1464).
    pub async fn _get_main_uom(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.product_tmpl_id._get_main_uom()`
        recs.recs("product_tmpl_id").await?.call("_get_main_uom", &[], &Object::new()).await
    }
}
