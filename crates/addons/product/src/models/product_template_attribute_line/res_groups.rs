//! Port of `odoo/addons/product/models/res_groups.py` (unit
//! product-mdl-product_template_attribute_line): `ResGroups` — the
//! `_inherit = 'res.groups'` extension of the product addon.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class ResGroups(models.Model)` (res_groups.py:6).
pub struct ResGroups;

impl ModelDef for ResGroups {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.groups'`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.groups"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_light_group_xmlids", _get_light_group_xmlids)]
    }
}

method! {
    /// `_get_light_group_xmlids(self)` (res_groups.py:9): the light group
    /// XML IDs of the base, extended with the product ones.
    pub async fn _get_light_group_xmlids(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut xmlids = match super::ret_value(ret, "res.groups._get_light_group_xmlids")? {
            // Python unpacks `*super()._get_light_group_xmlids()` into a tuple
            items @ (Value::Array(_) | Value::Tuple(_)) => items.as_slice().unwrap_or_default().to_vec(),
            _ => Vec::new(),
        };
        xmlids.extend([
            Value::from("product.group_product_pricelist"),
            Value::from("product.group_product_variant"),
            Value::from("product.group_show_uom_price"),
        ]);
        Ok(Ret::Value(Value::from_vec(xmlids)))
    }
}
