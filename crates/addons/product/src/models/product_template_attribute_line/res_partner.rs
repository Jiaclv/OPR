//! Port of `odoo/addons/product/models/res_partner.py` (unit
//! product-mdl-product_template_attribute_line): `ResPartner` — the
//! `_inherit = 'res.partner'` extension of the product addon.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef};
use odoo_orm::method;
use odoo_orm::method::{BoxedMethod, Method, MethodCtx, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `class ResPartner(models.Model)` (res_partner.py:9).
pub struct ResPartner;

impl ModelDef for ResPartner {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.partner'`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.partner"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // when the specific_property_product_pricelist is not defined
            // the fallback value may be computed with 2 ir.config_parameter
            // in self.env['product.pricelist']._get_partner_pricelist_multi
            // 1. res.partner.property_product_pricelist_{company_id}  # fallback for current company
            // 2. res.partner.property_product_pricelist               # fallback for all companies
            // `company_dependent=False` — behaves like a company dependent
            // field but is not company_dependent
            FieldDef::many2one("property_product_pricelist", "product.pricelist")
                .string("Pricelist")
                .compute("_compute_product_pricelist")
                .inverse("_inverse_product_pricelist")
                .domain(DomainSpec::Callable(Arc::new(product_pricelist_domain)))
                .help("Used for sales to the current partner")
                .tracking(true),
            // the specific pricelist to compute property_product_pricelist
            // this company dependent field shouldn't have any fallback in ir.default
            // `falsy_value_label=_lt("Default")` — no slot in the port's
            // FieldDef yet (see the status file)
            FieldDef::many2one("specific_property_product_pricelist", "product.pricelist")
                .string("Assigned Pricelist")
                .company_dependent(),
            FieldDef::boolean("is_pricelist_manually_set")
                .string("Is Pricelist Manually Set")
                .compute("_compute_is_pricelist_manually_set"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends_context('company')
            // @api.depends('property_product_pricelist', 'specific_property_product_pricelist')
            Method::new("_compute_is_pricelist_manually_set", _compute_is_pricelist_manually_set)
                .depends_context(&["company"])
                .depends(&["property_product_pricelist", "specific_property_product_pricelist"]),
            // @api.depends('country_id', 'specific_property_product_pricelist')
            // @api.depends_context('company', 'country_code')
            Method::new("_compute_product_pricelist", _compute_product_pricelist)
                .depends(&["country_id", "specific_property_product_pricelist"])
                .depends_context(&["company", "country_code"]),
            Method::new("_inverse_product_pricelist", _inverse_product_pricelist),
            Method::new("_synced_commercial_fields", _synced_commercial_fields),
        ]
    }
}

/// The `domain=lambda self: [('company_id', 'in', (self.env.company.id, False))]`
/// of `property_product_pricelist`.
pub(crate) fn product_pricelist_domain<'a>(
    recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx,
) -> BoxedMethod<'a> {
    Box::pin(async move {
        let company_id = recs.env().company().await?.get("id").await?;
        Ok(Ret::Value(v!([v!(["company_id", "in", v!([company_id, false])])])))
    })
}

method! {
    /// `_compute_is_pricelist_manually_set(self)` (res_partner.py:44).
    pub async fn _compute_is_pricelist_manually_set(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `defaults = self.env['product.pricelist']._get_country_pricelist_multi(
        //     self.country_id.ids)` — the result dict crosses the dynamic call
        // with the country ids as decimal keys and the pricelists as ids
        let country_ids = recs.recs("country_id").await?.int_ids()?;
        let defaults = super::ret_object(
            recs.model("product.pricelist")
                .call(
                    "_get_country_pricelist_multi",
                    &[Value::from_vec(country_ids.into_iter().map(Value::Int).collect::<Vec<Value>>())],
                    &Object::new(),
                )
                .await?,
            "product.pricelist._get_country_pricelist_multi",
        )?;
        for partner in recs.iter() {
            let country_id = partner.recs("country_id").await?.get("id").await?;
            // Python: `default_for_country = defaults.get(partner.country_id.id)`
            let default_for_country = country_id
                .as_i64()
                .and_then(|id| defaults.get(&id.to_string()))
                .cloned()
                .unwrap_or(Value::Bool(false));
            // Python: `partner.is_pricelist_manually_set =
            //     (partner.property_product_pricelist != default_for_country)`
            let property = partner.get("property_product_pricelist").await?;
            partner.set("is_pricelist_manually_set", !property.py_eq(&default_for_country)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_pricelist(self)` (res_partner.py:54).
    pub async fn _compute_product_pricelist(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `res = self.env['product.pricelist']._get_partner_pricelist_multi(self._ids)`
        // — the result dict crosses the dynamic call with the partner ids as
        // decimal keys and the pricelists as ids
        let partner_ids = recs.int_ids()?;
        let res = super::ret_object(
            recs.model("product.pricelist")
                .call(
                    "_get_partner_pricelist_multi",
                    &[Value::from_vec(partner_ids.into_iter().map(Value::Int).collect::<Vec<Value>>())],
                    &Object::new(),
                )
                .await?,
            "product.pricelist._get_partner_pricelist_multi",
        )?;
        for partner in recs.iter() {
            let id = partner.get("id").await?;
            // Python: `partner.property_product_pricelist = res.get(partner.id)`
            let pricelist = id
                .as_i64()
                .and_then(|id| res.get(&id.to_string()))
                .cloned()
                .unwrap_or(Value::Bool(false));
            partner.set("property_product_pricelist", pricelist).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_product_pricelist(self)` (res_partner.py:59).
    pub async fn _inverse_product_pricelist(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let country_ids = recs.recs("country_id").await?.int_ids()?;
        let defaults = super::ret_object(
            recs.model("product.pricelist")
                .call(
                    "_get_country_pricelist_multi",
                    &[Value::from_vec(country_ids.into_iter().map(Value::Int).collect::<Vec<Value>>())],
                    &Object::new(),
                )
                .await?,
            "product.pricelist._get_country_pricelist_multi",
        )?;
        for partner in recs.iter() {
            let country_id = partner.recs("country_id").await?.get("id").await?;
            // Python: `default_for_country = defaults.get(partner.country_id.id)` —
            // a pricelist id (or the falsy empty recordset)
            let default_for_country = country_id
                .as_i64()
                .and_then(|id| defaults.get(&id.to_string()))
                .cloned()
                .unwrap_or(Value::Bool(false));
            // Python: `actual = partner.specific_property_product_pricelist`
            let actual = partner.get("specific_property_product_pricelist").await?;
            // Python: `property_product_pricelist` — a read crosses as the id
            // (or the falsy empty recordset); `.id` of it is the value itself
            let property = partner.get("property_product_pricelist").await?;
            // Python: `if partner.property_product_pricelist or (actual and default_for_country
            //     and default_for_country.id != actual.id):`
            // update at each change country, and so erase old pricelist
            if property.is_truthy()
                || (actual.is_truthy() && default_for_country.is_truthy() && !default_for_country.py_eq(&actual))
            {
                // Python: `partner.specific_property_product_pricelist =
                //     False if partner.property_product_pricelist.id == default_for_country.id
                //     else partner.property_product_pricelist.id`
                let new_value = if property.py_eq(&default_for_country) {
                    Value::Bool(false)
                } else {
                    property.clone()
                };
                partner.set("specific_property_product_pricelist", new_value).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_synced_commercial_fields(self)` (res_partner.py:68).
    pub async fn _synced_commercial_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut fields = match super::ret_value(ret, "res.partner._synced_commercial_fields")? {
            items @ (Value::Array(_) | Value::Tuple(_)) => items.as_slice().unwrap_or_default().to_vec(),
            _ => Vec::new(),
        };
        fields.push(Value::from("specific_property_product_pricelist"));
        Ok(Ret::Value(Value::from_vec(fields)))
    }
}
