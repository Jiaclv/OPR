//! Port of `odoo/addons/product/models/product_template.py` lines 1049-1102
//! (unit product-mdl-product_template): the price context of the configurator
//! and the `_price_compute` helper of `ProductTemplate`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::shared::{ids_of_value, into_value, rec_ids_value, ret_value, res_id_key};

method! {
    /// `_get_product_price_context(self, combination)` (product_template.py:1051).
    pub(crate) async fn _get_product_price_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination: Value = p.get("combination", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `current_attributes_price_extra = [ptav.price_extra for ptav in
        //          combination.filtered(lambda ptav: ptav.price_extra and
        //          ptav.product_tmpl_id == self)]`
        let combination = recs.browse(ids_of_value(&combination));
        let this = recs.clone();
        let filtered = combination
            .filtered(|ptav| {
                let this = this.clone();
                Box::pin(async move {
                    let price_extra = ptav.get("price_extra").await?;
                    let same_template = ptav.recs("product_tmpl_id").await? == this;
                    Ok(price_extra.is_truthy() && same_template)
                })
            })
            .await?;
        let mut current_attributes_price_extra: Vec<Value> = Vec::new();
        for ptav in filtered.iter() {
            current_attributes_price_extra.push(ptav.get("price_extra").await?);
        }
        // Python: `if current_attributes_price_extra:
        //          res['current_attributes_price_extra'] = tuple(current_attributes_price_extra)`
        let mut res = Object::new();
        if !current_attributes_price_extra.is_empty() {
            res.insert(
                "current_attributes_price_extra".to_string(),
                Value::Tuple(current_attributes_price_extra),
            );
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_get_attributes_extra_price(self)` (product_template.py:1067).
    pub(crate) async fn _get_attributes_extra_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `return sum(self.env.context.get('current_attributes_price_extra', []))`
        let extras = recs
            .env()
            .context()
            .get("current_attributes_price_extra")
            .cloned()
            .unwrap_or(Value::Bool(false));
        let mut sum = 0.0;
        if let Some(items) = extras.as_slice() {
            for item in items {
                sum += item.to_f64().unwrap_or(0.0);
            }
        }
        Ok(Ret::Value(Value::from(sum)))
    }
}

method! {
    /// `_price_compute(self, price_type, uom=None, currency=None, company=None,
    /// date=False)` (product_template.py:1072).
    pub(crate) async fn _price_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price_type: String = p.get("price_type", String::new())?;
        let uom: Option<Value> = p.opt("uom")?;
        let currency: Option<Value> = p.opt("currency")?;
        let company: Option<Value> = p.opt("company")?;
        let date: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        // Python: `company = company or self.env.company`
        let company = match company {
            Some(company) if company.is_truthy() => recs.model("res.company").browse(ids_of_value(&company)),
            _ => recs.env().company().await?,
        };
        // Python: `self = self.with_company(company)`
        let mut this = recs.with_company(&company).await?;
        // Python: `if price_type == 'standard_price': self = self.sudo()` — the
        // standard_price field can only be seen by users in base.group_user; thus,
        // in order to compute the sale price from the cost for users not in this
        // group we fetch the standard price as the superuser.
        if price_type == "standard_price" {
            this = this.sudo(true);
        }
        // Python: `prices = dict.fromkeys(self.ids, 0.0)` — the dict crosses keyed
        // by the decimal string of the id (contract §13).
        let mut prices = Object::new();
        for id in this.ids() {
            prices.insert(res_id_key(id)?, Value::from(0.0f64));
        }
        for template in this.iter() {
            // Python: `price = template[price_type] or 0.0`
            let raw_price = template.get(&price_type).await?;
            let mut price = if raw_price.is_truthy() { raw_price.to_f64().unwrap_or(0.0) } else { 0.0 };
            // Python: `price_currency = template.currency_id`
            let mut price_currency = template.recs("currency_id").await?;
            if price_type == "standard_price" {
                // Python: `if not price and template.product_variant_ids:
                //          price = template.product_variant_ids[0].standard_price`
                let variants = template.recs("product_variant_ids").await?;
                if price == 0.0 && !variants.is_empty() {
                    price = variants.slice(0, Some(1)).get("standard_price").await?.to_f64().unwrap_or(0.0);
                }
                price_currency = template.recs("cost_currency_id").await?;
            } else if price_type == "list_price" {
                // Python: `price += template._get_attributes_extra_price()`
                let extra = into_value(template.call("_get_attributes_extra_price", &[], &Object::new()).await?);
                price += extra.to_f64().unwrap_or(0.0);
            }
            // Python: `if uom: price = template.uom_id._compute_price(price, uom)`
            if let Some(uom) = uom.as_ref().filter(|uom| uom.is_truthy()) {
                let converted = ret_value(
                    template
                        .recs("uom_id")
                        .await?
                        .call("_compute_price", &[Value::from(price), uom.clone()], &Object::new())
                        .await?,
                    "uom.uom._compute_price",
                )?;
                price = converted.to_f64().unwrap_or(0.0);
            }
            // Python: `if currency: price = price_currency._convert(price, currency, company,
            //          date=date)` — convert from current user company currency to asked one.
            //  This is right cause a field cannot be in more than one currency.
            if let Some(currency) = currency.as_ref().filter(|currency| currency.is_truthy()) {
                let mut kw = Object::new();
                kw.insert("date".to_string(), date.clone());
                let converted = ret_value(
                    price_currency
                        .call(
                            "_convert",
                            &[Value::from(price), currency.clone(), rec_ids_value(&company)?],
                            &kw,
                        )
                        .await?,
                    "res.currency._convert",
                )?;
                price = converted.to_f64().unwrap_or(0.0);
            }
            // Python: `prices[template.id] = price`
            prices.insert(res_id_key(&template.id()?)?, Value::from(price));
        }
        Ok(Ret::Value(Value::Object(prices)))
    }
}
