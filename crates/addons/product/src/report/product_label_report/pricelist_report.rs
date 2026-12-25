//! Port of `odoo/addons/product/report/product_pricelist_report.py` (unit
//! product-rep-product_label_report): `ProductPricelistReport` — the abstract
//! model of the pricelist report (pdf values and the html rendering through
//! ir.qweb).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use super::shared::{ids_of_value, id_or_false, rec_ids_value, ret_bool, ret_value};

/// `class ProductPricelistReport(models.AbstractModel)` (product_pricelist_report.py:7).
pub struct ProductPricelistReport;

impl ModelDef for ProductPricelistReport {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("report.product.report_pricelist")      // _name
            .description("Pricelist Report")                     // _description
            .abstract_()                                         // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_report_values", _get_report_values),
            // @api.readonly @api.model
            Method::new("get_html", get_html).model().readonly(),
            Method::new("_get_report_data", _get_report_data),
            Method::new("_get_product_data", _get_product_data),
        ]
    }
}

method! {
    /// `_get_report_values(self, docids, data)` (product_pricelist_report.py:11).
    async fn _get_report_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let docids: Vec<i64> = p.get("docids", Vec::new())?;
        let data: Value = p.get("data", Value::Null)?;
        p.done()?;
        let _ = docids;
        // Python: `return self._get_report_data(data, 'pdf')`
        Ok(recs.call("_get_report_data", &[data, v!("pdf")], &Object::new()).await?)
    }
}

method! {
    /// `get_html(self, data)` (product_pricelist_report.py:16),
    /// `@api.readonly @api.model`: the html rendering of the pricelist page.
    async fn get_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data: Value = p.get("data", Value::Null)?;
        p.done()?;
        // Python: `render_values = self._get_report_data(data, 'html')`
        let render_values = ret_value(
            recs.call("_get_report_data", &[data, v!("html")], &Object::new()).await?,
            "_get_report_data",
        )?;
        // Python: `return self.env['ir.qweb']._render('product.report_pricelist_page',
        //          render_values)` — the ir.qweb engine is the `base` addon
        Ok(recs
            .model("ir.qweb")
            .call("_render", &[v!("product.report_pricelist_page"), render_values], &Object::new())
            .await?)
    }
}

method! {
    /// `_get_report_data(self, data, report_type='html')`
    /// (product_pricelist_report.py:20): the context of the report.
    ///
    /// The recordset entries of the returned dict (`pricelist`, `docs`,
    /// `currency`) cross the dynamic calls as ids (contract §14).
    async fn _get_report_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data: Value = p.get("data", Value::Null)?;
        let report_type: String = p.get("report_type", "html".to_string())?;
        p.done()?;
        let data = data.as_object().cloned().unwrap_or_default();
        // Prices may be computed from the product cost, which is restricted to internal users
        // Python: `if not (self.env.su or self.env.user._is_internal()):
        //          raise AccessError(self.env._("Sorry, you are not allowed to access this document."))`
        let internal = recs.env().su()
            || ret_bool(
                recs.env().user().call("_is_internal", &[], &Object::new()).await?,
                "res.users._is_internal",
            )?;
        if !internal {
            return Err(OdooError::access("Sorry, you are not allowed to access this document."));
        }
        // Python: `quantities = data.get('quantities', [1])`
        let quantities = data.get("quantities").cloned().unwrap_or_else(|| v!([1]));
        // Python: `pricelist_id = data.get('pricelist_id') and int(data.get('pricelist_id'))`
        let pricelist_id = data.get("pricelist_id").and_then(Value::as_i64);
        // Python: `pricelist = self.env['product.pricelist'].browse(pricelist_id).exists()`
        let pricelist_model = recs.model("product.pricelist");
        let pricelist = pricelist_model
            .browse(pricelist_id.map_or_else(Vec::new, |id| vec![odoo_orm::identifiers::Id::Db(id)]))
            .exists()
            .await?;
        // Python: `if not pricelist: pricelist = self.env['product.pricelist'].search([], limit=1)`
        let pricelist = if pricelist.is_empty() {
            pricelist_model.search(&v!([]), 0, Some(1), None).await?
        } else {
            pricelist
        };
        // Python: `date_str = data.get('date')`
        // Python: `date = fields.Date.to_date(date_str) if date_str else fields.Date.context_today(self)`
        let date_value = data.get("date").cloned().unwrap_or(Value::Null);
        let date = if date_value.is_truthy() {
            odoo_orm::fields_temporal::date_to_date(&date_value)?
                .map(Value::Date)
                .ok_or_else(|| OdooError::internal(format!("{} is not a valid date", date_value.py_repr())))?
        } else {
            Value::Date(odoo_orm::fields_temporal::date_context_today(recs, None).await?)
        };
        // Python: `active_model = data.get('active_model', 'product.template')`
        let active_model = data
            .get("active_model")
            .and_then(Value::as_str)
            .unwrap_or("product.template")
            .to_string();
        // Python: `active_ids = data.get('active_ids') or []`
        let active_ids = data.get("active_ids").cloned().filter(Value::is_truthy).unwrap_or_else(|| v!([]));
        // Python: `is_product_tmpl = active_model == 'product.template'`
        let is_product_tmpl = active_model == "product.template";
        // Python: `ProductClass = self.env[active_model]`
        let product_class = recs.env().model(&active_model);
        // Python: `products = ProductClass.browse(active_ids) if active_ids else []`
        let products = if active_ids.is_truthy() {
            product_class.browse(ids_of_value(&active_ids))
        } else {
            product_class.browse(())
        };

        let mut products_data: Vec<Value> = Vec::new();
        for product in products.iter() {
            // Python: `self._get_product_data(is_product_tmpl, product, pricelist, quantities, date)`
            products_data.push(
                product_data(recs, is_product_tmpl, &product, &pricelist, &quantities, &date).await?,
            );
        }
        // We display a row with the category name in the xml every time
        // the category changes, so we need to make sure that the products list
        // is sorted by category.
        // Python: `products_data.sort(key=lambda x: x['category'] or '')`
        products_data.sort_by(|a, b| {
            let key = |value: &Value| -> String {
                value
                    .get("category")
                    .filter(|category| category.is_truthy())
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            key(a).cmp(&key(b))
        });

        // Python: `'currency': pricelist.currency_id or self.env.company.currency_id`
        let pricelist_currency = pricelist.recs("currency_id").await?;
        let currency = if !pricelist_currency.is_empty() {
            pricelist_currency
        } else {
            recs.env().company().await?.recs("currency_id").await?
        };
        Ok(Ret::Value(v!({
            "is_html_type": report_type == "html",
            "is_product_tmpl": is_product_tmpl,
            "display_pricelist_title": data.get("display_pricelist_title").cloned().unwrap_or(v!(false)).is_truthy(),
            "pricelist": id_or_false(&pricelist)?,
            "products": products_data,
            "quantities": quantities,
            "docs": id_or_false(&pricelist)?,
            "currency": id_or_false(&currency)?,
            "date": date,
        })))
    }
}

/// The body of `_get_product_data` (product_pricelist_report.py:61): the
/// report data of one product — the applicable uoms and the price of each
/// quantity for each uom (or the variants of a multi-variant template).
async fn product_data(
    recs: &Records,
    is_product_tmpl: bool,
    product: &Records,
    pricelist: &Records,
    quantities: &Value,
    date: &Value,
) -> OdooResult<Value> {
    // Python: `product = product.with_context(display_default_code=False)`
    let product = product.with_context(vals! {"display_default_code": false});
    // Python: `has_multiple_variants = is_product_tmpl and product.product_variant_count > 1`
    let has_multiple_variants = is_product_tmpl
        && product.get("product_variant_count").await?.to_i64().unwrap_or(0) > 1;

    // Determine applicable UoMs
    // Python: `if product._has_multiple_uoms() and not has_multiple_variants:`
    let multiple_uoms = ret_bool(
        product.call("_has_multiple_uoms", &[], &Object::new()).await?,
        "product._has_multiple_uoms",
    )?;
    let product_uoms = if multiple_uoms && !has_multiple_variants {
        // Python: `product_uoms = pricelist._get_related_uoms(product) + product.uom_id`
        let related = ret_value(
            pricelist
                .call("_get_related_uoms", &[super::shared::rec_ids_value(&product)?], &Object::new())
                .await?,
            "product.pricelist._get_related_uoms",
        )?;
        let related = recs.model("uom.uom").browse(ids_of_value(&related));
        related.concat_one(&product.recs("uom_id").await?)?
    } else {
        // Python: `product_uoms = product.uom_id`
        product.recs("uom_id").await?
    };

    // Python: `"price": {uom.id: {qty: {} for qty in quantities} for uom in product_uoms}`
    let quantities_list = quantities.as_slice().map(|items| items.to_vec()).unwrap_or_default();
    let mut prices = Object::new();
    for uom in product_uoms.iter() {
        let mut per_qty = Object::new();
        for quantity in &quantities_list {
            per_qty.insert(quantity.to_string(), v!({}));
        }
        prices.insert(super::shared::id_or_false(&uom)?.to_string(), Value::Object(per_qty));
    }

    // Python: `"name": product.name if is_product_tmpl else product.display_name`
    let name = if is_product_tmpl {
        product.get("name").await?
    } else {
        product.get("display_name").await?
    };
    // Python: `"uoms": product_uoms.read(["id", "name"])`
    let uoms_read = product_uoms.read(Some(&["id", "name"]), "_classic_read").await?;
    let uoms_value = Value::from_vec(uoms_read.into_iter().map(Value::Object).collect::<Vec<_>>());
    // Python: `"category": product.categ_id.name`
    let category_name = product.recs("categ_id").await?.get("name").await?;
    let mut data_object = vals! {
        "id": product.id()?.to_value(),
        "name": name,
        "price": prices,
        "uoms": uoms_value,
        "default_code": product.get("default_code").await?,
        "barcode": product.get("barcode").await?,
        "category": category_name,
        "show_product_data": Value::from(!has_multiple_variants),
    };

    if has_multiple_variants {
        // Expand variants when template has multiple variants
        // Python: `data["variants"] = [self._get_product_data(False, variant, pricelist,
        //          quantities, date) for variant in product.product_variant_ids]`
        let mut variants: Vec<Value> = Vec::new();
        for variant in product.recs("product_variant_ids").await?.iter() {
            // (the recursion is boxed: an async fn cannot recurse directly)
            variants.push(Box::pin(product_data(recs, false, &variant, pricelist, quantities, date)).await?);
        }
        data_object.insert("variants".to_string(), Value::from_vec(variants));
    } else {
        // Compute prices only when we actually show product data
        // Python: `for uom in product_uoms:
        //          for qty in quantities:
        //              data["price"][uom.id][qty] = pricelist._get_product_price(
        //                  product, qty, date=date, uom=uom)`
        for uom in product_uoms.iter() {
            for quantity in &quantities_list {
                let price = ret_value(
                    pricelist
                        .call(
                            "_get_product_price",
                            &[rec_ids_value(&product)?, quantity.clone()],
                            &vals! {"date": date.clone(), "uom": rec_ids_value(&uom)?},
                        )
                        .await?,
                    "product.pricelist._get_product_price",
                )?;
                let uom_key = id_or_false(&uom)?.to_string();
                if let Some(per_qty) = data_object
                    .get_mut("price")
                    .and_then(Value::as_object_mut)
                    .and_then(|prices| prices.get_mut(uom_key.as_str()))
                    .and_then(Value::as_object_mut)
                {
                    per_qty.insert(quantity.to_string(), price);
                }
            }
        }
    }
    Ok(Value::Object(data_object))
}

/// The recordset a dynamic-call `product` value stands for: the object
/// `{"model": <name>, "ids": [...]}` (the convention of the port for a
/// polymorphic recordset parameter); a bare id / id list browses on
/// `product.product`.
fn records_of_value(recs: &Records, value: &Value) -> Records {
    if let Some(object) = value.as_object() {
        if let Some(model) = object.get("model").and_then(Value::as_str) {
            let ids = object.get("ids").cloned().unwrap_or(Value::Null);
            return recs.env().model(model).browse(ids_of_value(&ids));
        }
    }
    recs.env().model("product.product").browse(ids_of_value(value))
}

method! {
    /// `_get_product_data(self, is_product_tmpl, product, pricelist,
    /// quantities, date)` (product_pricelist_report.py:61).
    ///
    /// The `product` recordset crosses the dynamic call as the
    /// `{"model": ..., "ids": [...]}` object (a `product.product` or a
    /// `product.template`); the `pricelist` as ids.
    async fn _get_product_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let is_product_tmpl: bool = p.get("is_product_tmpl", false)?;
        let product: Value = p.get("product", Value::Null)?;
        let pricelist: Value = p.get("pricelist", Value::Null)?;
        let quantities: Value = p.get("quantities", Value::Null)?;
        let date: Value = p.get("date", Value::Null)?;
        p.done()?;
        let product_recs = records_of_value(recs, &product);
        let pricelist_recs = recs.model("product.pricelist").browse(ids_of_value(&pricelist));
        let data = product_data(recs, is_product_tmpl, &product_recs, &pricelist_recs, &quantities, &date).await?;
        Ok(Ret::Value(data))
    }
}
