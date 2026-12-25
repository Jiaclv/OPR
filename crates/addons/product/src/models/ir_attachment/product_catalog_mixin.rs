//! Port of `odoo/addons/product/models/product_catalog_mixin.py` (unit
//! product-mdl-ir_attachment): `ProductCatalogMixin` (abstract
//! `product.catalog.mixin`).
//!
//! This mixin allows one model to work with the product catalog. It assumes
//! the model using this mixin has a O2M field to a model inheriting from the
//! `product.catalog.line.mixin`.
//!
//! Every `self._get_*` call goes through the method chain (`recs.call`),
//! because the documents using the mixin override those methods. The recordset
//! parameters whose comodel is not fixed (`parent_record`, `catalog_line`)
//! cross the dynamic calls as the object `{"model": <name>, "ids": [...]}`;
//! `product` and `uom` cross as plain ids on `product.product` / `uom.uom`.
//! The dicts Python keys by record ids (`catalog_data`, the `:recordset`
//! groups) are objects keyed by the decimal id string.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{
    db_id, db_ids_of_value, parent_record_value, py_f64, rec_ids_value, records_of_parent_value, ret_object,
    ret_records, ret_string, ret_value,
};

/// `class ProductCatalogMixin(models.AbstractModel)` (product_catalog_mixin.py:8).
pub struct ProductCatalogMixin;

impl ModelDef for ProductCatalogMixin {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.catalog.mixin") // _name
            .description("Product Catalog Mixin") // _description
            .abstract_() // models.AbstractModel
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.readonly
            Method::new("action_add_from_catalog", action_add_from_catalog).readonly(),
            Method::new("_get_action_add_from_catalog_extra_context", _get_action_add_from_catalog_extra_context),
            Method::new("_get_catalog_currency", _get_catalog_currency),
            Method::new("_show_prices", _show_prices),
            Method::new("_get_product_catalog_domain", _get_product_catalog_domain),
            Method::new("_get_product_catalog_order_line_info", _get_product_catalog_order_line_info),
            Method::new("_get_product_catalog_order_data", _get_product_catalog_order_data),
            Method::new("_get_product_catalog_default_prices", _get_product_catalog_default_prices),
            Method::new("_get_product_catalog_default_unit_price", _get_product_catalog_default_unit_price),
            Method::new("_is_readonly", _is_readonly),
            Method::new("_get_product_price_type", _get_product_price_type),
            Method::new("_get_product_catalog_product_data", _get_product_catalog_product_data),
            Method::new("_get_product_catalog_uom_data", _get_product_catalog_uom_data),
            Method::new("_get_product_catalog_record_lines", _get_product_catalog_record_lines),
            Method::new("_update_order_line_info", _update_order_line_info),
            Method::new("_get_updated_order_line_info", _get_updated_order_line_info),
            Method::new("_catalog_create_new_line", _catalog_create_new_line),
            Method::new("_catalog_prepare_new_line_vals", _catalog_prepare_new_line_vals),
        ]
    }
}

method! {
    /// `action_add_from_catalog(self)` (product_catalog_mixin.py:17),
    /// `@api.readonly`.
    pub async fn action_add_from_catalog(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `self.env.ref("product.product_view_kanban_catalog").id`
        let kanban_view = recs
            .env()
            .ref_("product.product_view_kanban_catalog", true)
            .await?
            .ok_or_else(|| OdooError::internal("No record found for unique ID product.product_view_kanban_catalog"))?;
        let search_view = recs
            .env()
            .ref_("product.product_view_search_catalog", true)
            .await?
            .ok_or_else(|| OdooError::internal("No record found for unique ID product.product_view_search_catalog"))?;
        let additional_context = ret_object(
            recs.call("_get_action_add_from_catalog_extra_context", &[], &Object::new()).await?,
            "_get_action_add_from_catalog_extra_context",
        )?;
        // context = {**self.env.context, **additional_context}
        let mut context = recs.env().context().clone();
        for (key, value) in &additional_context {
            context.insert(key.clone(), value.clone());
        }
        context.shift_remove("form_view_ref");
        Ok(Ret::Value(vals! {
            "type": "ir.actions.act_window",
            "name": "Products", // self.env._("Products")
            "res_model": "product.product",
            "views": v!([v!([db_id(&kanban_view.id()?)?, "kanban"]), v!([false, "form"])]),
            "search_view_id": v!([db_id(&search_view.id()?)?, "search"]),
            "domain": ret_value(
                recs.call("_get_product_catalog_domain", &[], &Object::new()).await?,
                "_get_product_catalog_domain",
            )?,
            "context": Value::Object(context),
        }.into()))
    }
}

method! {
    /// `_get_action_add_from_catalog_extra_context(self)`
    /// (product_catalog_mixin.py:34).
    pub async fn _get_action_add_from_catalog_extra_context(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        Params::new(args, kwargs).done()?;
        // Python: `if not (child_field := self.env.context.get("child_field"))`
        let child_field = match recs.env().context().get("child_field") {
            Some(child_field) if child_field.is_truthy() => child_field.clone(),
            _ => return Err(OdooError::validation("Catalog missing the child field to update.")),
        };
        // Python: `if child_field not in self._fields`
        let Some(child_field) = child_field.as_str().map(str::to_string) else {
            return Err(OdooError::validation("Wrong catalog child field!"));
        };
        if recs.class().field(&child_field).is_none() {
            return Err(OdooError::validation("Wrong catalog child field!"));
        }
        let mut extra_context = Object::new();
        extra_context.insert("product_catalog_order_id".to_string(), recs.id()?.to_value());
        extra_context.insert("product_catalog_order_model".to_string(), Value::from(recs.model_name()));
        let currency = ret_records(recs.call("_get_catalog_currency", &[], &Object::new()).await?, "_get_catalog_currency")?;
        extra_context.insert("product_catalog_currency_id".to_string(), db_id(&currency.id()?)?.into());
        // Python: `**({"show_prices": True} if self._show_prices() else {})`
        let show_prices = ret_value(recs.call("_show_prices", &[], &Object::new()).await?, "_show_prices")?;
        if show_prices.is_truthy() {
            extra_context.insert("show_prices".to_string(), Value::Bool(true));
        }
        Ok(Ret::Value(Value::Object(extra_context)))
    }
}

method! {
    /// `_get_catalog_currency(self)` (product_catalog_mixin.py:46).
    pub async fn _get_catalog_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(recs.env().company().await?.recs("currency_id").await?.into())
    }
}

method! {
    /// `_show_prices(self)` (product_catalog_mixin.py:49).
    pub async fn _show_prices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_get_product_catalog_domain(self)` (product_catalog_mixin.py:52):
    /// determine the domain to search for products in the catalog.
    pub async fn _get_product_catalog_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        use odoo_orm::domains::{CondValue, Domain};
        // (Domain("company_id", "=", False) | Domain("company_id", "parent_of", self.company_id.id))
        // & Domain("type", "!=", "combo")
        let domain = Domain::condition("company_id", "=", CondValue::Value(Value::Bool(false)))
            .or_(Domain::condition(
                "company_id",
                "parent_of",
                CondValue::Value(recs.get("company_id").await?),
            ))
            .and_(Domain::condition("type", "!=", CondValue::Value(Value::from("combo"))));
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_get_product_catalog_order_line_info(self, product_ids, **kwargs)`
    /// (product_catalog_mixin.py:58): return products information to be shown
    /// in the catalog.
    ///
    /// Combines default product data from `_get_product_catalog_order_data` to
    /// the data of existing catalog lines (`_get_product_catalog_lines_data`).
    ///
    /// :param product_ids: The products currently displayed in the product
    ///                     catalog, as a list of `product.product` ids.
    /// :param kwargs: additional values given for inherited models.
    pub async fn _get_product_catalog_order_line_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_ids: Value = p.get("product_ids", Value::Null)?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        let products = recs.model("product.product").browse(
            db_ids_of_value(&product_ids).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        // catalog_data = self._get_product_catalog_order_data(products, **kwargs)
        let mut catalog_data = ret_object(
            recs.call("_get_product_catalog_order_data", &[rec_ids_value(&products)?], &extra_kwargs).await?,
            "_get_product_catalog_order_data",
        )?;
        // lines_by_product = self._get_product_catalog_record_lines(product_ids, **kwargs)
        let lines_by_product = ret_object(
            recs.call("_get_product_catalog_record_lines", &[product_ids.clone()], &extra_kwargs).await?,
            "_get_product_catalog_record_lines",
        )?;
        // the comodel of the child field holds the lines (Python receives the
        // child field through **kwargs)
        let child_field = extra_kwargs
            .get("child_field")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("the catalog calls need the child_field in the kwargs"))?;
        let line_model = line_comodel(recs, child_field)?;
        for (product_id, lines) in &lines_by_product {
            let lines = recs.model(&line_model).browse(
                db_ids_of_value(lines).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
            );
            let mut kwargs_with_parent = extra_kwargs.clone();
            kwargs_with_parent.insert("parent_record".to_string(), parent_record_value(recs)?);
            let lines_data = ret_object(
                lines.call("_get_product_catalog_lines_data", &[], &kwargs_with_parent).await?,
                "_get_product_catalog_lines_data",
            )?;
            // Python: `catalog_data[product.id] = {**catalog_data[product.id], **lines._get_product_catalog_lines_data(...)}`
            let Some(Value::Object(product_data)) = catalog_data.get_mut(product_id) else {
                return Err(OdooError::internal(format!(
                    "_get_product_catalog_order_data has no entry for product {product_id}"
                )));
            };
            for (key, value) in lines_data {
                product_data.insert(key, value);
            }
        }
        Ok(Ret::Value(Value::Object(catalog_data)))
    }
}

method! {
    /// `_get_product_catalog_order_data(self, products, **kwargs)`
    /// (product_catalog_mixin.py:81): return the products base catalog data.
    ///
    /// This data is superseded by the lines data obtained through
    /// `_get_product_catalog_lines_data`.
    ///
    /// Note: this method allows to batch data computation for all the displayed
    /// catalog products, whereas `_get_product_catalog_product_data` provides
    /// product-specific data.
    ///
    /// :param products: The products currently displayed in the product
    ///                  catalog, as a `product.product` recordset.
    /// :param kwargs: additional values forwarded to called methods.
    pub async fn _get_product_catalog_order_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let products_value: Value = p.get("products", Value::Null)?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        let products = recs.model("product.product").browse(
            db_ids_of_value(&products_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        let default_prices = ret_object(
            recs.call("_get_product_catalog_default_prices", &[rec_ids_value(&products)?], &extra_kwargs).await?,
            "_get_product_catalog_default_prices",
        )?;
        // Python: `catalog_is_readonly = bool(self and self._is_readonly())`
        let catalog_is_readonly = !recs.is_empty()
            && ret_value(recs.call("_is_readonly", &[], &Object::new()).await?, "_is_readonly")?.is_truthy();
        let mut res = Object::new();
        for product in products.iter() {
            let product_id = db_id(&product.id()?)?.to_string();
            let mut entry = Object::new();
            entry.insert("quantity".to_string(), v!(0));
            entry.insert("readOnly".to_string(), Value::from(catalog_is_readonly));
            // Python: `**({"price": default_prices[product.id]} if product.id in default_prices else {})`
            if let Some(price) = default_prices.get(&product_id) {
                entry.insert("price".to_string(), price.clone());
            }
            let product_data = ret_object(
                recs.call("_get_product_catalog_product_data", &[rec_ids_value(&product)?], &extra_kwargs).await?,
                "_get_product_catalog_product_data",
            )?;
            for (key, value) in product_data {
                entry.insert(key, value);
            }
            res.insert(product_id, Value::Object(entry));
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_get_product_catalog_default_prices(self, products, *, uom=None, **kwargs)`
    /// (product_catalog_mixin.py:109).
    pub async fn _get_product_catalog_default_prices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let products_value: Value = p.get("products", Value::Null)?;
        let uom: Option<Value> = p.opt("uom")?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        // Python: `if not self or not self._show_prices(): return {}`
        if recs.is_empty() || !ret_value(recs.call("_show_prices", &[], &Object::new()).await?, "_show_prices")?.is_truthy() {
            return Ok(Ret::Value(Value::Object(Object::new())));
        }
        let price_type = ret_string(
            recs.call("_get_product_price_type", &[], &Object::new()).await?,
            "_get_product_price_type",
        )?;
        let currency = ret_records(recs.call("_get_catalog_currency", &[], &Object::new()).await?, "_get_catalog_currency")?;
        let products = recs.model("product.product").browse(
            db_ids_of_value(&products_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        let mut kwargs = extra_kwargs;
        kwargs.insert("uom".to_string(), uom.unwrap_or(Value::Null));
        kwargs.insert("currency".to_string(), rec_ids_value(&currency)?);
        // Python: `products._price_compute(price_type, uom=uom, currency=...)`
        let prices = ret_value(
            products.call("_price_compute", &[Value::from(price_type)], &kwargs).await?,
            "product.product._price_compute",
        )?;
        Ok(Ret::Value(prices))
    }
}

method! {
    /// `_get_product_catalog_default_unit_price(self, product, uom, **kwargs)`
    /// (product_catalog_mixin.py:117).
    pub async fn _get_product_catalog_default_unit_price(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let product_value: Value = p.get("product", Value::Null)?;
        let uom: Option<Value> = p.opt("uom")?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        let mut kwargs = extra_kwargs;
        kwargs.insert("uom".to_string(), uom.unwrap_or(Value::Null));
        let prices = ret_object(
            recs.call("_get_product_catalog_default_prices", &[product_value.clone()], &kwargs).await?,
            "_get_product_catalog_default_prices",
        )?;
        let product_id = db_ids_of_value(&product_value)
            .first()
            .copied()
            .ok_or_else(|| OdooError::internal("_get_product_catalog_default_unit_price needs a product id"))?;
        let price = prices.get(&product_id.to_string()).cloned().ok_or_else(|| {
            OdooError::internal(format!("KeyError: {product_id} (no default price for the product)"))
        })?;
        Ok(Ret::Value(price))
    }
}

method! {
    /// `_is_readonly(self)` (product_catalog_mixin.py:120): determine whether
    /// the current record can be updated.
    pub async fn _is_readonly(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_get_product_price_type(self)` (product_catalog_mixin.py:125):
    /// specify the price type that should be computed as product 'price' in
    /// the catalog.
    pub async fn _get_product_price_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!("list_price")))
    }
}

method! {
    /// `_get_product_catalog_product_data(self, product, **kwargs)`
    /// (product_catalog_mixin.py:130): return a product base data.
    ///
    /// :param product: The product, as a `product.product` record.
    /// :param kwargs: additional values forwarded to called methods.
    pub async fn _get_product_catalog_product_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_value: Value = p.get("product", Value::Null)?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        let product = recs.model("product.product").browse(
            db_ids_of_value(&product_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        let mut data = Object::new();
        data.insert("productType".to_string(), product.get("type").await?);
        // Python: `product.code or ""`
        let code = product.get("code").await?;
        data.insert("code".to_string(), if code.is_truthy() { code } else { Value::from("") });
        let uom = product.recs("uom_id").await?;
        let uom_data = ret_object(
            recs.call(
                "_get_product_catalog_uom_data",
                &[rec_ids_value(&product)?, rec_ids_value(&uom)?],
                &extra_kwargs,
            )
            .await?,
            "_get_product_catalog_uom_data",
        )?;
        for (key, value) in uom_data {
            data.insert(key, value);
        }
        Ok(Ret::Value(Value::Object(data)))
    }
}

method! {
    /// `_get_product_catalog_uom_data(self, product, uom, **kwargs)`
    /// (product_catalog_mixin.py:142): return a product uom data.
    ///
    /// :param product: The product, as a `product.product` record.
    /// :param uom: The uom, as a `uom.uom` record.
    /// :param kwargs: additional values available for overrides.
    pub async fn _get_product_catalog_uom_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_value: Value = p.get("product", Value::Null)?;
        let uom_value: Value = p.get("uom", Value::Null)?;
        let (_, _extra_kwargs) = p.remaining();
        p.done()?;
        let uom = recs.model("uom.uom").browse(
            db_ids_of_value(&uom_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        // Python: `if not self.env["res.groups"]._is_feature_enabled("uom.group_uom")`
        let feature_enabled = ret_value(
            recs.model("res.groups").call("_is_feature_enabled", &[v!("uom.group_uom")], &Object::new()).await?,
            "res.groups._is_feature_enabled",
        )?
        .is_truthy();
        let product_id = db_ids_of_value(&product_value)
            .first()
            .copied()
            .ok_or_else(|| OdooError::internal("_get_product_catalog_uom_data needs a product id"))?;
        let product = recs.model("product.product").browse(vec![odoo_orm::identifiers::Id::Db(product_id)]);
        if !feature_enabled {
            return Ok(Ret::Value(vals! {"uomId": db_id(&uom.id()?)?}.into()));
        }
        let available_uoms = ret_records(
            product.call("_get_available_uoms", &[], &Object::new()).await?,
            "product.product._get_available_uoms",
        )?;
        // Python: `product._get_available_uoms().read(["name", "factor"])`
        let rows = available_uoms.read(Some(&["name", "factor"]), "_classic_read").await?;
        let product_uom = product.recs("uom_id").await?;
        Ok(Ret::Value(vals! {
            "availableUoms": Value::from_vec(rows.into_iter().map(Value::Object).collect::<Vec<_>>()),
            "uomId": db_id(&uom.id()?)?,
            "uomDisplayName": uom.get("display_name").await?,
            "productUomFactor": py_f64(&product_uom.get("factor").await?, "product.uom_id.factor")?
                / py_f64(&uom.get("factor").await?, "uom.factor")?,
            "productUomDisplayName": product_uom.get("display_name").await?,
        }.into()))
    }
}

method! {
    /// `_get_product_catalog_record_lines(self, product_ids, child_field, **kwargs)`
    /// (product_catalog_mixin.py:160): return the record's lines grouped by
    /// product.
    ///
    /// :param product_ids: The products currently displayed in the product
    ///                     catalog, as a list of `product.product` ids.
    /// :param child_field: name of the one2many field holding the catalog lines.
    pub async fn _get_product_catalog_record_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_ids: Value = p.get("product_ids", Value::Null)?;
        let child_field: String = p.get("child_field", String::new())?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        let lines = recs.recs(&child_field).await?;
        let mut kwargs_with_parent = extra_kwargs.clone();
        kwargs_with_parent.insert("parent_record".to_string(), parent_record_value(recs)?);
        // lines_to_consider = self[child_field].filtered(lambda child:
        //     child.product_id.id in product_ids
        //     and child._consider_in_catalog(parent_record=self, **kwargs))
        let lines_to_consider = lines
            .filtered(|child| {
                let product_ids = product_ids.clone();
                let kwargs_with_parent = kwargs_with_parent.clone();
                Box::pin(async move {
                    let product_id = child.recs("product_id").await?.get("id").await?;
                    let in_product_ids = product_ids
                        .as_slice()
                        .unwrap_or_default()
                        .iter()
                        .any(|candidate| candidate.py_eq(&product_id));
                    let considered = ret_value(
                        child.call("_consider_in_catalog", &[], &kwargs_with_parent).await?,
                        "_consider_in_catalog",
                    )?
                    .is_truthy();
                    Ok(in_product_ids && considered)
                })
            })
            .await?;
        // Python: `return lines_to_consider.grouped("product_id")` — the port
        // keys the groups by the decimal product id string, with the line ids
        // as values (recordsets cross the dynamic calls as ids, contract §13)
        let groups = lines_to_consider.grouped_field("product_id").await?;
        let mut by_product = Object::new();
        for (_key, (product_id, lines)) in groups {
            let product_id = product_id.to_string();
            by_product.insert(product_id, rec_ids_value(&lines)?);
        }
        Ok(Ret::Value(Value::Object(by_product)))
    }
}

method! {
    /// `_update_order_line_info(self, product, quantity, uom, child_field, **kwargs)`
    /// (product_catalog_mixin.py:175): update the line information for a given
    /// product or create a new one if none exists yet.
    ///
    /// :param product: recordset of `product.product`.
    /// :param quantity: The product's quantity.
    /// :param uom: recordset of `uom.uom`.
    /// :param child_field: name of the one2many field holding the catalog lines.
    /// :param kwargs: additional values forwarded to called methods.
    ///
    /// :return: The updated product catalog data.
    pub async fn _update_order_line_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_value: Value = p.get("product", Value::Null)?;
        let quantity: f64 = p.get("quantity", 0.0)?;
        let uom_value: Value = p.get("uom", Value::Null)?;
        let child_field: String = p.get("child_field", String::new())?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        recs.ensure_one()?;
        if ret_value(recs.call("_is_readonly", &[], &Object::new()).await?, "_is_readonly")?.is_truthy() {
            return Err(OdooError::validation("You cannot add or remove products from this record."));
        }
        let product = recs.model("product.product").browse(
            db_ids_of_value(&product_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        product.ensure_one()?;
        let uom = recs.model("uom.uom").browse(
            db_ids_of_value(&uom_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        let child_lines = recs.recs(&child_field).await?;
        let mut kwargs_with_parent = extra_kwargs.clone();
        kwargs_with_parent.insert("parent_record".to_string(), parent_record_value(recs)?);
        let existing_lines = child_lines
            .filtered(|line| {
                let product_id = product.id();
                let kwargs_with_parent = kwargs_with_parent.clone();
                Box::pin(async move {
                    let product_id = product_id?;
                    let same_product = line.recs("product_id").await?.get("id").await?.py_eq(&product_id.to_value());
                    let considered = ret_value(
                        line.call("_consider_in_catalog", &[], &kwargs_with_parent).await?,
                        "_consider_in_catalog",
                    )?
                    .is_truthy();
                    Ok(same_product && considered)
                })
            })
            .await?;
        let mut catalog_line = existing_lines.browse(());
        if !existing_lines.is_empty() {
            if existing_lines.len() > 1 {
                return Err(OdooError::validation(
                    "There are multiple lines with the same product, please update those one by \
                     one and not through the catalog.",
                ));
            }
            if quantity == 0.0
                && ret_value(
                    existing_lines.call("_can_be_unlinked_from_catalog", &[], &Object::new()).await?,
                    "_can_be_unlinked_from_catalog",
                )?
                .is_truthy()
            {
                existing_lines.call("unlink", &[], &Object::new()).await?;
                catalog_line = existing_lines.browse(());
            } else {
                catalog_line = existing_lines.clone();
                catalog_line
                    .call("_update_catalog_quantity", &[v!(quantity), rec_ids_value(&uom)?], &extra_kwargs)
                    .await?;
            }
        } else if quantity > 0.0 {
            catalog_line = ret_records(
                recs.call(
                    "_catalog_create_new_line",
                    &[v!(child_field), rec_ids_value(&product)?, v!(quantity), rec_ids_value(&uom)?],
                    &extra_kwargs,
                )
                .await?,
                "_catalog_create_new_line",
            )?;
        }
        // Python: `return self._get_updated_order_line_info(catalog_line, product, uom, **kwargs)`
        Ok(Ret::Value(ret_value(
            recs.call(
                "_get_updated_order_line_info",
                &[parent_record_value(&catalog_line)?, rec_ids_value(&product)?, rec_ids_value(&uom)?],
                &extra_kwargs,
            )
            .await?,
            "_get_updated_order_line_info",
        )?))
    }
}

method! {
    /// `_get_updated_order_line_info(self, catalog_line, product, uom, **kwargs)`
    /// (product_catalog_mixin.py:221): return the updated product information
    /// to be shown in the catalog.
    pub async fn _get_updated_order_line_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let catalog_line_value: Value = p.get("catalog_line", Value::Null)?;
        let product_value: Value = p.get("product", Value::Null)?;
        let uom_value: Value = p.get("uom", Value::Null)?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        if !ret_value(recs.call("_show_prices", &[], &Object::new()).await?, "_show_prices")?.is_truthy() {
            return Ok(Ret::Value(Value::Object(Object::new())));
        }
        let catalog_line = records_of_parent_value(recs, &catalog_line_value)?;
        let unit_price = if !catalog_line.is_empty() {
            let mut kwargs_with_parent = extra_kwargs.clone();
            kwargs_with_parent.insert("parent_record".to_string(), parent_record_value(recs)?);
            ret_value(
                catalog_line.call("_get_catalog_unit_price", &[], &kwargs_with_parent).await?,
                "_get_catalog_unit_price",
            )?
        } else {
            let mut kwargs_with_uom = extra_kwargs.clone();
            kwargs_with_uom.insert("uom".to_string(), uom_value.clone());
            ret_value(
                recs.call("_get_product_catalog_default_unit_price", &[product_value.clone()], &kwargs_with_uom).await?,
                "_get_product_catalog_default_unit_price",
            )?
        };
        Ok(Ret::Value(vals! {"price": unit_price}.into()))
    }
}

method! {
    /// `_catalog_create_new_line(self, child_field, product, quantity, uom, **kwargs)`
    /// (product_catalog_mixin.py:233): create a new product line according to
    /// the provided values.
    pub async fn _catalog_create_new_line(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let product_value: Value = p.get("product", Value::Null)?;
        let quantity: f64 = p.get("quantity", 0.0)?;
        let uom_value: Value = p.get("uom", Value::Null)?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        recs.ensure_one()?;
        let vals = ret_object(
            recs.call(
                "_catalog_prepare_new_line_vals",
                &[v!(child_field.clone()), product_value, v!(quantity), uom_value],
                &extra_kwargs,
            )
            .await?,
            "_catalog_prepare_new_line_vals",
        )?;
        // Python: `self.env[self._fields[child_field].comodel_name].create(vals)`
        let comodel_name = line_comodel(recs, &child_field)?;
        let line = ret_records(
            recs.model(&comodel_name).call("create", &[Value::Object(vals)], &Object::new()).await?,
            "create",
        )?;
        recs.call("_validate_fields", &[v!([v!(child_field)])], &Object::new()).await?;
        Ok(line.into())
    }
}

method! {
    /// `_catalog_prepare_new_line_vals(self, child_field, product, quantity, uom, **kwargs)`
    /// (product_catalog_mixin.py:243): prepare the data of the new product
    /// line according to the provided values.
    pub async fn _catalog_prepare_new_line_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let product_value: Value = p.get("product", Value::Null)?;
        let quantity: f64 = p.get("quantity", 0.0)?;
        let uom_value: Value = p.get("uom", Value::Null)?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        let _ = &extra_kwargs;
        let comodel = recs.model(&line_comodel(recs, &child_field)?);
        let field = recs.class().get_field(&child_field)?;
        let inverse_name = inverse_name_of(field)?;
        let quantity_field = ret_string(comodel.call("_get_quantity_field", &[], &Object::new()).await?, "_get_quantity_field")?;
        let uom_field = ret_string(
            comodel.call("_get_product_uom_field", &[], &Object::new()).await?,
            "_get_product_uom_field",
        )?;
        // Python: `"sequence": (self[child_field][-1:].sequence or 1) + 1`
        let lines = recs.recs(&child_field).await?;
        let last_sequence = if lines.is_empty() {
            0
        } else {
            lines.slice(lines.len() - 1, None).get("sequence").await?.to_i64().unwrap_or(0)
        };
        // Python: `(x.sequence or 1)` — the falsy integer is 0
        let sequence = if last_sequence != 0 { last_sequence } else { 1 } + 1;
        let product = recs.model("product.product").browse(
            db_ids_of_value(&product_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        let uom = comodel.model("uom.uom").browse(
            db_ids_of_value(&uom_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        // the vals keys of `_get_quantity_field` / `_get_product_uom_field`
        // and of the inverse field are dynamic: build the object by hand
        let mut vals = Object::new();
        vals.insert(inverse_name, recs.id()?.to_value());
        vals.insert("product_id".to_string(), db_id(&product.id()?)?.into());
        vals.insert(quantity_field, Value::from(quantity));
        vals.insert(uom_field, db_id(&uom.id()?)?.into());
        vals.insert("sequence".to_string(), Value::Int(sequence));
        Ok(Ret::Value(vals.into()))
    }
}

/// The comodel of the child field (`self._fields[child_field].comodel_name`).
fn line_comodel(recs: &Records, child_field: &str) -> OdooResult<String> {
    let field = recs.class().get_field(child_field)?;
    field
        .comodel()
        .map(str::to_string)
        .ok_or_else(|| OdooError::internal(format!("the catalog child field {child_field:?} is not relational")))
}

/// The inverse name of the child field
/// (`self._fields[child_field].inverse_name`).
fn inverse_name_of(field: &odoo_orm::fields::FieldDef) -> OdooResult<String> {
    match &field.args {
        odoo_orm::fields::FieldArgs::One2many { inverse_name, .. } => inverse_name
            .clone()
            .ok_or_else(|| OdooError::internal(format!("the field {} has no inverse_name", field.name))),
        _ => Err(OdooError::internal(format!("the field {} is not a one2many", field.name))),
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
    use odoo_orm::method::{Method, MethodFn};
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of the mixin.
    fn fn_of(name: &str) -> MethodFn {
        ProductCatalogMixin.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// A fresh `MethodCtx` positioned on a single-method chain: enough for the
    /// method bodies that never call `super()`.
    fn no_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }

    /// The 18 methods of the mixin, in the Python file order.
    #[test]
    fn test_methods_match_the_python_definitions() {
        let meta = ProductCatalogMixin.meta();
        assert_eq!(meta.name.as_deref(), Some("product.catalog.mixin"));
        assert_eq!(meta.description.as_deref(), Some("Product Catalog Mixin"));
        assert!(meta.abstract_);
        let methods = ProductCatalogMixin.methods();
        assert_eq!(
            methods.iter().map(|m| m.name).collect::<Vec<_>>(),
            vec![
                "action_add_from_catalog",
                "_get_action_add_from_catalog_extra_context",
                "_get_catalog_currency",
                "_show_prices",
                "_get_product_catalog_domain",
                "_get_product_catalog_order_line_info",
                "_get_product_catalog_order_data",
                "_get_product_catalog_default_prices",
                "_get_product_catalog_default_unit_price",
                "_is_readonly",
                "_get_product_price_type",
                "_get_product_catalog_product_data",
                "_get_product_catalog_uom_data",
                "_get_product_catalog_record_lines",
                "_update_order_line_info",
                "_get_updated_order_line_info",
                "_catalog_create_new_line",
                "_catalog_prepare_new_line_vals",
            ]
        );
        let action = methods.iter().find(|m| m.name == "action_add_from_catalog").unwrap();
        assert!(action.flags.readonly);
    }

    // `@api.model` fixture methods: the stand-ins of the methods the
    // comodels define at runtime (the feature flag of `res.groups`, the price
    // computation of `product.product`, the quantity-field conventions and
    // the identity uom conversion of the fixture uom).
    method! {
        async fn fixture_false(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _feature: Value = p.get("feature", Value::Null)?;
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!(false)))
        }
    }

    method! {
        /// `product.product._price_compute(price_type, uom=..., currency=...)`
        /// fixture: one price per product id, keyed by the decimal id string.
        async fn fixture_price_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _price_type: Value = p.get("price_type", Value::Null)?;
            let (_, _extra) = p.remaining();
            let mut prices = Object::new();
            for product in recs.iter() {
                prices.insert(super::db_id(&product.id()?)?.to_string(), v!(42.0));
            }
            Ok(Ret::Value(Value::Object(prices)))
        }
    }

    method! {
        /// `uom.uom._compute_quantity(qty=..., to_unit=...)` fixture: the
        /// identity conversion (the fixture uoms have a factor of 1).
        async fn fixture_compute_quantity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let qty: f64 = p.get("qty", 0.0)?;
            let _to_unit: Value = p.get("to_unit", Value::Null)?;
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!(qty)))
        }
    }

    method! {
        /// `product.catalog.line.mixin._get_quantity_field` fixture: the
        /// `sale.order.line` convention.
        async fn fixture_quantity_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Params::new(args, kwargs).done()?;
            let _ = recs;
            Ok(Ret::Value(v!("product_uom_qty")))
        }
    }

    method! {
        /// `product.catalog.line.mixin._get_product_uom_field` fixture.
        async fn fixture_uom_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Params::new(args, kwargs).done()?;
            let _ = recs;
            Ok(Ret::Value(v!("product_uom")))
        }
    }

    /// Install the base methods, then the unit's ones, then the fixture
    /// methods (the fixture chain entries are the last of their name). The
    /// grouping is a `Vec`: indexmap is not a dependency of this crate.
    fn install_methods(class: &mut ModelClass, unit_methods: Vec<Method>, fixture_methods: Vec<Method>) {
        // most-derived first: the unit's methods go before the base ones
        let mut all: Vec<Method> = unit_methods;
        all.extend(odoo_orm::models::base_model_methods());
        all.extend(fixture_methods);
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
    }

    /// A registry with the mixin, the `sale.order.line` line fixture, the
    /// products/uom/companies on the null cursor; the environment carries
    /// `allowed_company_ids` so that `env.company` does not need `res.users`.
    async fn test_env() -> Environment {
        let mut registry = Registry::init("product_catalog_mixin_test", Vec::new());
        let mut class = ModelClass::new("product.catalog.mixin", ProductCatalogMixin.meta());
        let mut fields = vec![FieldDef::id(), FieldDef::char("display_name"), FieldDef::many2one("company_id", "res.company")];
        fields.push(FieldDef::one2many("order_line_ids", "sale.order.line", "order_id"));
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.catalog.mixin", &name);
            class.fields.insert(name, field);
        }
        install_methods(&mut class, ProductCatalogMixin.methods(), Vec::new());
        registry.set_model("product.catalog.mixin", Arc::new(class));

        // the line fixture: the catalog line mixin's methods + the quantity
        // field conventions of sale.order.line (the fixture overrides replace
        // the mixin's raising `_get_quantity_field` / `_get_product_uom_field`)
        let mut line = ModelClass::new("sale.order.line", ModelMeta::new("sale.order.line"));
        for field in [
            FieldDef::id(),
            FieldDef::many2one("product_id", "product.product"),
            FieldDef::float("product_uom_qty"),
            FieldDef::many2one("product_uom", "uom.uom"),
            FieldDef::integer("sequence"),
            FieldDef::many2one("order_id", "product.catalog.mixin"),
        ] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("sale.order.line", &name);
            line.fields.insert(name, field);
        }
        let line_methods = super::super::product_catalog_line_mixin::ProductCatalogLineMixin
            .methods()
            .into_iter()
            .filter(|method| !matches!(method.name, "_get_quantity_field" | "_get_product_uom_field"))
            .collect::<Vec<_>>();
        install_methods(
            &mut line,
            line_methods,
            vec![
                Method::new("_get_quantity_field", fixture_quantity_field).model(),
                Method::new("_get_product_uom_field", fixture_uom_field).model(),
            ],
        );
        registry.set_model("sale.order.line", Arc::new(line));

        let mut product = ModelClass::new("product.product", ModelMeta::new("product.product"));
        for field in [
            FieldDef::id(),
            FieldDef::char("type"),
            FieldDef::char("code"),
            FieldDef::float("list_price"),
            FieldDef::many2one("uom_id", "uom.uom"),
        ] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.product", &name);
            product.fields.insert(name, field);
        }
        install_methods(&mut product, Vec::new(), vec![Method::new("_price_compute", fixture_price_compute).model()]);
        registry.set_model("product.product", Arc::new(product));

        let mut groups = ModelClass::new("res.groups", ModelMeta::new("res.groups"));
        groups.fields.insert("id".to_string(), FieldDef::id());
        install_methods(&mut groups, Vec::new(), vec![Method::new("_is_feature_enabled", fixture_false).model()]);
        registry.set_model("res.groups", Arc::new(groups));

        let mut uom = ModelClass::new("uom.uom", ModelMeta::new("uom.uom"));
        for field in [FieldDef::id(), FieldDef::char("name"), FieldDef::float("factor")] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("uom.uom", &name);
            uom.fields.insert(name, field);
        }
        install_methods(&mut uom, Vec::new(), vec![Method::new("_compute_quantity", fixture_compute_quantity).model()]);
        registry.set_model("uom.uom", Arc::new(uom));

        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        for field in [FieldDef::id(), FieldDef::many2one("currency_id", "res.currency")] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("res.company", &name);
            company.fields.insert(name, field);
        }
        registry.set_model("res.company", Arc::new(company));
        let mut currency = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        currency.fields.insert("id".to_string(), FieldDef::id());
        registry.set_model("res.currency", Arc::new(currency));

        let env = Environment::new(
            odoo::sql_db::Cursor::null("product_catalog_mixin_test"),
            odoo::init::SUPERUSER_ID,
            vals! {"allowed_company_ids": v!([1])},
            true,
            Arc::new(registry),
        )
        .expect("environment");
        // seed the current company: `env.company()` browses it and reads its
        // currency (the null cursor would raise MissingError on an unseeded
        // row)
        env.model("res.company")
            .browse(vec![Id::Db(1)])
            .update_cache(vals! {"currency_id": 1}, false)
            .await
            .unwrap();
        env
    }

    /// The catalog record with cached values and lines.
    async fn order(env: &Environment, line_ids: &[i64]) -> Records {
        let recs = env.model("product.catalog.mixin").browse(vec![Id::Db(5)]);
        recs.update_cache(
            vals! {
                "company_id": false,
                "order_line_ids": Value::from_vec(line_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()),
            },
            false,
        )
        .await
        .unwrap();
        recs
    }

    /// Seed the fixture products, uoms and lines of the catalog tests.
    async fn seed_catalog(env: &Environment) {
        for (id, type_, code, uom_id) in [(1, "product", "PROD", 1), (2, "combo", "", 1)] {
            let product = env.model("product.product").browse(vec![Id::Db(id)]);
            product
                .update_cache(vals! {"type": type_, "code": code, "uom_id": uom_id}, false)
                .await
                .unwrap();
        }
        let uom = env.model("uom.uom").browse(vec![Id::Db(1)]);
        uom.update_cache(vals! {"name": "Units", "factor": 1.0}, false).await.unwrap();
        for (id, product_id, qty, uom) in [(11, 1, 2.0, 1), (12, 2, 1.0, 1)] {
            let line = env.model("sale.order.line").browse(vec![Id::Db(id)]);
            line.update_cache(vals! {"product_id": product_id, "product_uom_qty": qty, "product_uom": uom}, false)
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn test_get_product_catalog_domain_shape() {
        let env = test_env().await;
        let recs = env.model("product.catalog.mixin").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"company_id": 3}, false).await.unwrap();
        let domain = ret_value(
            fn_of("_get_product_catalog_domain")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap(),
            "_get_product_catalog_domain",
        )
        .unwrap();
        // Python: (company_id = False | company_id parent_of 3) & type != 'combo'
        assert_eq!(
            domain,
            v!([
                v!("&"),
                v!("|"),
                v!(["company_id", "=", false]),
                v!(["company_id", "parent_of", 3]),
                v!(["type", "!=", "combo"]),
            ])
        );
    }

    #[tokio::test]
    async fn test_get_action_extra_context_requires_the_child_field() {
        let env = test_env().await;
        // no child_field in the context: ValidationError
        let recs = env.model("product.catalog.mixin").browse(vec![Id::Db(1)]);
        let err = fn_of("_get_action_add_from_catalog_extra_context")(&recs, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("Catalog missing the child field to update."), "{err}");
        // a child_field missing from _fields: ValidationError (Python reads
        // the child field from the environment context)
        let recs = recs.with_context(vals! {"child_field": "no_such_field"});
        let err = fn_of("_get_action_add_from_catalog_extra_context")(&recs, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("Wrong catalog child field!"), "{err}");
    }

    #[tokio::test]
    async fn test_get_action_extra_context_values() {
        let env = test_env().await;
        let recs = env.model("product.catalog.mixin").browse(vec![Id::Db(5)]);
        recs.update_cache(vals! {"company_id": false}, false).await.unwrap();
        let recs = recs.with_context(vals! {"child_field": "order_line_ids"});
        let extra = ret_object(
            fn_of("_get_action_add_from_catalog_extra_context")(&recs, &[], &Object::new(), &mut no_ctx())
                .await
                .unwrap(),
            "extra_context",
        )
        .unwrap();
        assert_eq!(extra.get("product_catalog_order_id"), Some(&v!(5)));
        assert_eq!(extra.get("product_catalog_order_model"), Some(&v!("product.catalog.mixin")));
        assert_eq!(extra.get("product_catalog_currency_id"), Some(&v!(1)));
        assert_eq!(extra.get("show_prices"), Some(&v!(true)));
    }

    #[tokio::test]
    async fn test_is_readonly_and_price_type_defaults() {
        let env = test_env().await;
        let recs = env.model("product.catalog.mixin").browse(vec![Id::Db(1)]);
        assert!(
            !ret_value(fn_of("_is_readonly")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap(), "_is_readonly")
                .unwrap()
                .is_truthy()
        );
        assert_eq!(
            ret_string(fn_of("_get_product_price_type")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap(), "t")
                .unwrap(),
            "list_price"
        );
    }

    #[tokio::test]
    async fn test_show_prices_is_true() {
        let env = test_env().await;
        let recs = env.model("product.catalog.mixin");
        assert!(
            ret_value(fn_of("_show_prices")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap(), "_show_prices")
                .unwrap()
                .is_truthy()
        );
    }

    #[tokio::test]
    async fn test_get_product_catalog_default_prices_empty_self_is_empty() {
        let env = test_env().await;
        let recs = env.model("product.catalog.mixin");
        let prices = ret_object(
            fn_of("_get_product_catalog_default_prices")(
                &recs,
                &[v!([1])],
                &vals! {"child_field": "order_line_ids"},
                &mut no_ctx(),
            )
            .await
            .unwrap(),
            "prices",
        )
        .unwrap();
        assert!(prices.is_empty());
    }

    #[tokio::test]
    async fn test_get_product_catalog_uom_data_without_the_feature() {
        let env = test_env().await;
        seed_catalog(&env).await;
        let recs = env.model("product.catalog.mixin");
        // `res.groups._is_feature_enabled("uom.group_uom")` is the fixture
        // False: the shortcut object, keyed `uomId` only
        let data = ret_object(
            fn_of("_get_product_catalog_uom_data")(&recs, &[v!(1), v!(1)], &Object::new(), &mut no_ctx())
                .await
                .unwrap(),
            "uom_data",
        )
        .unwrap();
        assert_eq!(data.len(), 1);
        assert_eq!(data.get("uomId"), Some(&v!(1)));
    }

    #[tokio::test]
    async fn test_get_product_catalog_record_lines_groups_by_product() {
        let env = test_env().await;
        seed_catalog(&env).await;
        let recs = order(&env, &[11, 12]).await;
        let by_product = ret_object(
            recs.call(
                "_get_product_catalog_record_lines",
                &[v!([1, 2])],
                &vals! {"child_field": "order_line_ids"},
            )
            .await
            .unwrap(),
            "_get_product_catalog_record_lines",
        )
        .unwrap();
        // the combo product (2) is not considered in the catalog: only the
        // line 11 of the product 1 remains; the keys are the decimal id strings
        assert_eq!(by_product.len(), 1);
        assert_eq!(by_product.get("1"), Some(&v!([11])));
    }

    #[tokio::test]
    async fn test_get_product_catalog_order_data_entries() {
        let env = test_env().await;
        seed_catalog(&env).await;
        let recs = order(&env, &[]).await;
        let data = ret_object(
            recs.call(
                "_get_product_catalog_order_data",
                &[v!([1])],
                &vals! {"child_field": "order_line_ids"},
            )
            .await
            .unwrap(),
            "_get_product_catalog_order_data",
        )
        .unwrap();
        let entry = data.get("1").and_then(Value::as_object).expect("an entry for the product 1");
        assert_eq!(entry.get("quantity"), Some(&v!(0)));
        assert_eq!(entry.get("readOnly"), Some(&v!(false)));
        assert_eq!(entry.get("price"), Some(&v!(42.0)));
        assert_eq!(entry.get("productType"), Some(&v!("product")));
        assert_eq!(entry.get("code"), Some(&v!("PROD")));
        assert_eq!(entry.get("uomId"), Some(&v!(1)));
    }

    #[tokio::test]
    async fn test_get_product_catalog_order_line_info_merges_the_lines() {
        let env = test_env().await;
        seed_catalog(&env).await;
        let recs = order(&env, &[11]).await;
        let data = ret_object(
            recs.call(
                "_get_product_catalog_order_line_info",
                &[v!([1])],
                &vals! {"child_field": "order_line_ids"},
            )
            .await
            .unwrap(),
            "info",
        )
        .unwrap();
        let entry = data.get("1").and_then(Value::as_object).expect("an entry for the product 1");
        // the lines data supersede the product data: the quantity of the line
        // (2, in the identity uom conversion) and the price of the line
        assert_eq!(entry.get("quantity"), Some(&v!(2.0)));
        assert_eq!(entry.get("price"), Some(&v!(42.0)));
        assert_eq!(entry.get("readOnly"), Some(&v!(false)));
    }

    #[tokio::test]
    async fn test_update_order_line_info_with_a_zero_quantity_and_no_line() {
        let env = test_env().await;
        seed_catalog(&env).await;
        let recs = order(&env, &[]).await;
        // no existing line and quantity 0: nothing is created, the updated
        // info of the empty catalog line is `{}`'s shape... the default unit
        // price of the product
        let info = ret_value(
            recs.call(
                "_update_order_line_info",
                &[v!(1), v!(0.0), v!(1), v!("order_line_ids")],
                &Object::new(),
            )
            .await
            .unwrap(),
            "info",
        )
        .unwrap();
        assert_eq!(info, Value::Object(vals! {"price": 42.0}));
    }

    #[tokio::test]
    async fn test_catalog_prepare_new_line_vals() {
        let env = test_env().await;
        seed_catalog(&env).await;
        // with an existing line: the sequence is the last one + 1
        let recs = order(&env, &[11]).await;
        let line11 = env.model("sale.order.line").browse(vec![Id::Db(11)]);
        line11.update_cache(vals! {"sequence": 7}, false).await.unwrap();
        let vals = ret_object(
            recs.call(
                "_catalog_prepare_new_line_vals",
                &[v!("order_line_ids"), v!(1), v!(3.0), v!(1)],
                &Object::new(),
            )
            .await
            .unwrap(),
            "vals",
        )
        .unwrap();
        assert_eq!(vals.get("order_id"), Some(&v!(5)));
        assert_eq!(vals.get("product_id"), Some(&v!(1)));
        assert_eq!(vals.get("product_uom_qty"), Some(&v!(3.0)));
        assert_eq!(vals.get("product_uom"), Some(&v!(1)));
        assert_eq!(vals.get("sequence"), Some(&v!(8)));
        // without any line (a fresh environment: an empty o2m value does not
        // overwrite the cached lines of the shared one): the sequence is 1 + 1
        let env = test_env().await;
        seed_catalog(&env).await;
        let recs = order(&env, &[]).await;
        let vals = ret_object(
            recs.call(
                "_catalog_prepare_new_line_vals",
                &[v!("order_line_ids"), v!(1), v!(3.0), v!(1)],
                &Object::new(),
            )
            .await
            .unwrap(),
            "vals",
        )
        .unwrap();
        assert_eq!(vals.get("sequence"), Some(&v!(2)));
    }
}

