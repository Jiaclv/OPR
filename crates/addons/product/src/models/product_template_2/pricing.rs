//! Port of `odoo/addons/product/models/product_template.py` lines 1825-1852
//! (unit product-mdl-product_template_2): the contextual pricing helpers of
//! `ProductTemplate` — the pricelist taken from the context and the price
//! lookup through it, the product-document domain and the list price hook.

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::shared::{ids_of_value, rec_ids_value, ret_records};

method! {
    /// `get_contextual_price(self, product=None)` (product_template.py:1825).
    pub(crate) async fn get_contextual_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product: Option<Value> = p.opt("product")?;
        p.done()?;
        // Python: `return self._get_contextual_price(product=product)`
        let mut price_kwargs = Object::new();
        price_kwargs.insert("product".to_string(), product.unwrap_or(null));
        Ok(recs.call("_get_contextual_price", &[], &price_kwargs).await?)
    }
}

method! {
    /// `_get_contextual_price(self, product=None)` (product_template.py:1828).
    pub(crate) async fn _get_contextual_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product: Option<Value> = p.opt("product")?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `pricelist = self._get_contextual_pricelist()`
        let pricelist = ret_records(
            recs.call("_get_contextual_pricelist", &[], &Object::new()).await?,
            &recs.model("product.pricelist"),
            "_get_contextual_pricelist",
        )?;
        // Python: `quantity = self.env.context.get('quantity', 1.0)`
        let quantity = recs.env().context().get("quantity").cloned().unwrap_or_else(|| v!(1.0));
        // Python: `uom = self.env['uom.uom'].browse(self.env.context.get('uom'))`
        let uom_value = recs.env().context().get("uom").cloned().unwrap_or(null);
        let uom = recs.model("uom.uom").browse(ids_of_value(&uom_value));
        // Python: `date = self.env.context.get('date')`
        let date = recs.env().context().get("date").cloned().unwrap_or(null);
        // Python: `return pricelist._get_product_price(product or self, quantity,
        //          uom=uom, date=date)`
        let target = match product.filter(|value| value.is_truthy()) {
            Some(value) => value,
            None => rec_ids_value(recs)?,
        };
        Ok(pricelist
            .call(
                "_get_product_price",
                &[target, quantity],
                &vals! {"uom": rec_ids_value(&uom)?, "date": date},
            )
            .await?)
    }
}

method! {
    /// `_get_contextual_pricelist(self)` (product_template.py:1836): get the
    /// contextual pricelist.
    ///
    /// This method is meant to be overriden in other standard modules.
    pub(crate) async fn _get_contextual_pricelist(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.env['product.pricelist'].browse(self.env.context.get('pricelist'))`
        let pricelist_value = recs.env().context().get("pricelist").cloned().unwrap_or(null);
        Ok(Ret::Records(recs.model("product.pricelist").browse(ids_of_value(&pricelist_value))))
    }
}

method! {
    /// `_get_product_document_domain(self)` (product_template.py:1843): the
    /// domain of the documents attached to the template or its variants.
    pub(crate) async fn _get_product_document_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `(Domain('res_model', '=', 'product.template') & Domain('res_id', 'in', self.ids))
        //          | (Domain('res_model', '=', 'product.product') &
        //             Domain('res_id', 'in', self.product_variant_ids.ids))`
        let tmpl_ids = recs.int_ids()?;
        let variant_ids = recs.recs("product_variant_ids").await?.int_ids()?;
        let ids_value = |ids: &[i64]| Value::from_vec(ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>());
        let domain = Domain::condition(
            "res_model",
            "=",
            CondValue::from_value(v!("product.template")),
        )
        .and_(Domain::condition("res_id", "in", CondValue::from_value(ids_value(&tmpl_ids))))
        .or_(
            Domain::condition("res_model", "=", CondValue::from_value(v!("product.product"))).and_(
                Domain::condition("res_id", "in", CondValue::from_value(ids_value(&variant_ids))),
            ),
        );
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_get_list_price(self, price)` (product_template.py:1848): get the
    /// product sales price from a public price based on taxes defined on the
    /// product. To be overridden in accounting module.
    pub(crate) async fn _get_list_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price: Value = p.get("price", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(price))
    }
}
