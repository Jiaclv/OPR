//! Port of `odoo/addons/product/models/res_config_settings.py` (unit
//! product-mdl-product_template_attribute_line): `ResConfigSettings` — the
//! `_inherit = 'res.config.settings'` extension of the product addon.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class ResConfigSettings(models.TransientModel)` (res_config_settings.py:6).
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.config.settings'`, no `_name`: a pure extension
        // (the `TransientModel` nature comes from the defining class).
        ModelMeta::extending(&["res.config.settings"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // `implied_group='uom.group_uom'` — the port's FieldDef has no
            // slot for the settings-specific parameters yet (see the status
            // file); the classification falls back on the `group_` prefix.
            FieldDef::boolean("group_uom").string("Units of Measure & Packagings"),
            FieldDef::boolean("group_show_uom_price").string("Base Unit Price"),
            FieldDef::boolean("group_product_variant").string("Variants"),
            FieldDef::boolean("module_loyalty").string("Promotions, Coupons, Gift Card & Loyalty Program"),
            FieldDef::boolean("module_product_barcodelookup").string("Barcode Database"),
            FieldDef::boolean("group_product_pricelist").string("Pricelists"),
            FieldDef::selection(
                "product_weight_in_lbs",
                SelectionSpec::Static(vec![
                    ("0".into(), "Kilograms (kg)".into()),
                    ("1".into(), "Pounds (lb)".into()),
                ]),
            )
            .string("Weight unit of measure")
            .default(v!("0")),
            FieldDef::selection(
                "product_volume_volume_in_cubic_feet",
                SelectionSpec::Static(vec![
                    ("0".into(), "Cubic Meters (m³)".into()),
                    ("1".into(), "Cubic Feet (ft³)".into()),
                ]),
            )
            .string("Volume unit of measure")
            .default(v!("0")),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.onchange('group_product_pricelist')
            Method::new("_onchange_group_sale_pricelist", _onchange_group_sale_pricelist)
                .onchange(&["group_product_pricelist"]),
            Method::new("set_values", set_values),
        ]
    }
}

method! {
    /// `_onchange_group_sale_pricelist(self)` (res_config_settings.py:26),
    /// `@api.onchange('group_product_pricelist')`.
    pub async fn _onchange_group_sale_pricelist(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self.group_product_pricelist:`
        if !recs.get("group_product_pricelist").await?.is_truthy() {
            // Python: `active_pricelist = self.env['product.pricelist'].sudo().search_count(
            //     [('active', '=', True)], limit=1)`
            let active_pricelist = recs
                .model("product.pricelist")
                .sudo(true)
                .search_count(&v!([v!(["active", "=", true])]), Some(1))
                .await?;
            if active_pricelist > 0 {
                return Ok(Ret::Value(vals! {
                    "warning": vals! {
                        "message": "You are deactivating the pricelist feature. \
                                    Every active pricelist will be archived.",
                    },
                }
                .into()));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `set_values(self)` (res_config_settings.py:38).
    pub async fn set_values(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `had_group_pl = self.default_get(['group_product_pricelist'])['group_product_pricelist']`
        let defaults = super::ret_object(
            recs.call("default_get", &[v!(["group_product_pricelist"])], &Object::new()).await?,
            "res.config.settings.default_get",
        )?;
        let had_group_pl = defaults.get("group_product_pricelist").map(Value::is_truthy).unwrap_or(false);
        cx.call_super(recs, args, kwargs).await?;
        // Python: `if self.group_product_pricelist and not had_group_pl:`
        let group_pricelist = recs.get("group_product_pricelist").await?.is_truthy();
        if group_pricelist && !had_group_pl {
            // Python: `self.env['res.company']._activate_or_create_pricelists()`
            recs.model("res.company")
                .call("_activate_or_create_pricelists", &[], &Object::new())
                .await?;
        } else if !group_pricelist {
            // Python: `self.env['product.pricelist'].sudo().search([]).action_archive()`
            let pricelists = recs.model("product.pricelist").sudo(true).search(&v!([]), 0, None, None).await?;
            pricelists.call("action_archive", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}
