//! Port of `odoo/addons/product/models/res_currency.py` (unit
//! product-mdl-product_template_attribute_line): `ResCurrency` — the
//! `_inherit = 'res.currency'` extension of the product addon.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class ResCurrency(models.Model)` (res_currency.py:7).
pub struct ResCurrency;

impl ModelDef for ResCurrency {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.currency'`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.currency"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_activate_group_multi_currency", _activate_group_multi_currency),
            Method::new("write", write),
        ]
    }
}

method! {
    /// `_activate_group_multi_currency(self)` (res_currency.py:10): for
    /// Sale/POS, the multi currency flows require pricelists.
    pub async fn _activate_group_multi_currency(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cx.call_super(recs, args, kwargs).await?;
        // Python: `if not self.env.user.has_group('product.group_product_pricelist'):`
        let has_group = super::ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("product.group_product_pricelist")], &Object::new())
                .await?,
            "res.users.has_group",
        )?;
        if !has_group.is_truthy() {
            // Python: `group_user = self.env.ref('base.group_user').sudo()`
            let group_user = recs
                .env()
                .ref_("base.group_user", true)
                .await?
                .unwrap_or_else(|| recs.env().model("res.groups"))
                .sudo(true);
            // Python: `group_user._apply_group(self.env.ref('product.group_product_pricelist'))`
            let product_group = recs.env().ref_("product.group_product_pricelist", true).await?;
            let product_group = product_group.unwrap_or_else(|| recs.env().model("res.groups"));
            group_user
                .call("_apply_group", &[super::rec_ids_value(&product_group)?], &Object::new())
                .await?;
            // Python: `self.env['res.company']._activate_or_create_pricelists()`
            recs.model("res.company")
                .call("_activate_or_create_pricelists", &[], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `write(vals)` (res_currency.py:18): archive the pricelist when the
    /// linked currency is archived.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        // Python: `if self and 'active' in vals and not vals['active']:`
        if !recs.is_empty() && vals.contains_key("active") && !vals.get("active").map(Value::is_truthy).unwrap_or(true) {
            // Python: `self.env['product.pricelist'].search([('currency_id', 'in',
            //     self.ids)]).action_archive()`
            let ids_value = super::rec_ids_value(recs)?;
            let pricelists = recs
                .model("product.pricelist")
                .search(&v!([v!(["currency_id", "in", ids_value])]), 0, None, None)
                .await?;
            pricelists.call("action_archive", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}
