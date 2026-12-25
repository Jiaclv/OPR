//! Port of `odoo/addons/product/models/res_company.py` (unit
//! product-mdl-product_template_attribute_line): `ResCompany` — the
//! `_inherit = "res.company"` extension of the product addon.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class ResCompany(models.Model)` (res_company.py:6).
pub struct ResCompany;

impl ModelDef for ResCompany {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = "res.company"`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.company"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("_activate_or_create_pricelists", _activate_or_create_pricelists),
            Method::new("_get_default_pricelist_vals", _get_default_pricelist_vals),
            Method::new("write", write),
        ]
    }
}

method! {
    /// `create(vals_list)` (res_company.py:9), `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        p.get::<Value>("vals_list", Value::Null)?;
        p.done()?;
        let companies = super::ret_records(cx.call_super(recs, args, kwargs).await?, "res.company.create super")?;
        companies.call("_activate_or_create_pricelists", &[], &Object::new()).await?;
        Ok(companies.into())
    }
}

method! {
    /// `_activate_or_create_pricelists(self)` (res_company.py:15): manage the
    /// default pricelists for needed companies.
    pub async fn _activate_or_create_pricelists(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.env.context.get('disable_company_pricelist_creation'): return`
        if recs.env().context().get("disable_company_pricelist_creation").map(Value::is_truthy).unwrap_or(false) {
            return Ok(Ret::None);
        }
        // Python: `if self.env.user.has_group('product.group_product_pricelist'):`
        let enabled = super::ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("product.group_product_pricelist")], &Object::new())
                .await?,
            "res.users.has_group",
        )?;
        if !enabled.is_truthy() {
            return Ok(Ret::None);
        }
        // Python: `companies = self or self.env['res.company'].search([])`
        let companies = if recs.is_empty() {
            recs.model("res.company").search(&v!([]), 0, None, None).await?
        } else {
            recs.clone()
        };
        // Python: `ProductPricelist = self.env['product.pricelist'].sudo()`
        let product_pricelist = recs.model("product.pricelist").sudo(true);
        // Python: `default_pricelists_sudo = ProductPricelist.with_context(active_test=False).search(
        //     [('item_ids', '=', False), ('company_id', 'in', companies.ids)])`
        let default_pricelists = product_pricelist
            .with_context(vals! {"active_test": false})
            .search(
                &v!([v!(["item_ids", "=", false]), v!(["company_id", "in", super::rec_ids_value(&companies)?])]),
                0,
                None,
                None,
            )
            .await?;
        // Python: `.filtered(lambda pl: pl.currency_id == pl.company_id.currency_id)`
        let default_pricelists = default_pricelists
            .filtered(|pl| {
                Box::pin(async move {
                    Ok(pl.recs("currency_id").await? == pl.recs("company_id").await?.recs("currency_id").await?)
                })
            })
            .await?;
        default_pricelists.call("action_unarchive", &[], &Object::new()).await?;
        // Python: `companies_without_pricelist = companies.filtered(
        //     lambda c: c.id not in default_pricelists_sudo.company_id.ids)`
        let with_pricelist_ids = default_pricelists.recs("company_id").await?.int_ids()?;
        let companies_without_pricelist = companies
            .filtered(|c| {
                let with_pricelist_ids = with_pricelist_ids.clone();
                Box::pin(async move {
                    let id = c.get("id").await?.as_i64();
                    Ok(!matches!(id, Some(id) if with_pricelist_ids.contains(&id)))
                })
            })
            .await?;
        // Python: `ProductPricelist.create([company._get_default_pricelist_vals()
        //     for company in companies_without_pricelist])`
        let mut vals_list = Vec::with_capacity(companies_without_pricelist.len());
        for company in companies_without_pricelist.iter() {
            let vals = super::ret_value(
                company.call("_get_default_pricelist_vals", &[], &Object::new()).await?,
                "res.company._get_default_pricelist_vals",
            )?;
            vals_list.push(Object::from_value(&vals)?);
        }
        if !vals_list.is_empty() {
            product_pricelist
                .call(
                    "create",
                    &[Value::from_vec(vals_list.into_iter().map(Value::Object).collect::<Vec<Value>>())],
                    &Object::new(),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_default_pricelist_vals(self)` (res_company.py:36): add values to
    /// the default pricelist at company creation or activation of the
    /// pricelist.
    ///
    /// Note: self.ensure_one()
    ///
    /// :rtype: dict
    pub async fn _get_default_pricelist_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let currency_id = recs.recs("currency_id").await?.get("id").await?;
        let company_id = recs.get("id").await?;
        Ok(Ret::Value(vals! {
            "name": "Default",
            "currency_id": currency_id,
            "company_id": company_id,
            "sequence": 10,
        }
        .into()))
    }
}

method! {
    /// `write(vals)` (res_company.py:53): delay the automatic creation of
    /// pricelists post-company update.
    ///
    /// This makes sure that the pricelist(s) automatically created are created
    /// with the right currency.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // Python: `if not vals.get('currency_id'): return super().write(vals)`
        let currency_id = vals.get("currency_id").cloned().unwrap_or(Value::Bool(false));
        if !currency_id.is_truthy() {
            return cx.call_super(recs, args, kwargs).await;
        }
        // Python: `enabled_pricelists = self.env.user.has_group('product.group_product_pricelist')`
        let enabled_pricelists = super::ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("product.group_product_pricelist")], &Object::new())
                .await?,
            "res.users.has_group",
        )?;
        // Python: `res = super(ResCompany,
        //     self.with_context(disable_company_pricelist_creation=True)).write(vals)`
        let derived = recs.with_context(vals! {"disable_company_pricelist_creation": true});
        let res = cx.call_super(&derived, args, kwargs).await?;
        // Python: `if not enabled_pricelists and self.env.user.has_group('product.group_product_pricelist'):`
        let now_enabled = super::ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("product.group_product_pricelist")], &Object::new())
                .await?,
            "res.users.has_group",
        )?;
        if !enabled_pricelists.is_truthy() && now_enabled.is_truthy() {
            // Python: `self.browse()._activate_or_create_pricelists()`
            recs.browse(())
                .call("_activate_or_create_pricelists", &[], &Object::new())
                .await?;
        }
        Ok(res)
    }
}
