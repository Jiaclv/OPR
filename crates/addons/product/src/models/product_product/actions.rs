//! Port of the action methods of
//! `odoo/addons/product/models/product_product.py` (unit
//! product-mdl-product_product): `action_open_label_layout`,
//! `open_product_template`, `action_open_documents` and
//! `action_open_packaging_barcodes` (product_product.py:1224-1267).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use crate::product_product::{rec_ids_value, ret_object};

method! {
    /// `action_open_label_layout(self)` (product_product.py:1227),
    /// `@api.readonly`.
    pub async fn action_open_label_layout(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if any(product.type == 'service' for product in self):`
        for product in recs.iter() {
            if product.get("type").await?.as_str() == Some("service") {
                // Python: `raise ValidationError(_('Labels cannot be printed for products of service type'))`
                return Err(OdooError::validation("Labels cannot be printed for products of service type"));
            }
        }
        // Python: `action = self.env['ir.actions.act_window']._for_xml_id(
        //     'product.action_open_label_layout')`
        let mut action = ret_object(
            recs.model("ir.actions.act_window")
                .call("_for_xml_id", &[v!("product.action_open_label_layout")], &Object::new())
                .await?,
            "ir.actions.act_window._for_xml_id",
        )?;
        // Python: `action['context'] = {'default_product_ids': self.ids}`
        action.insert(
            "context".to_string(),
            vals! {"default_product_ids": rec_ids_value(recs)?}.into(),
        );
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `open_product_template(self)` (product_product.py:1234): utility
    /// method used to add an "Open Template" button in product views.
    pub async fn open_product_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(vals! {
            "type": "ir.actions.act_window",
            "res_model": "product.template",
            "view_mode": "form",
            "res_id": recs.recs("product_tmpl_id").await?.get("id").await?,
            "target": "new",
        }
        .into()))
    }
}

method! {
    /// `action_open_documents(self)` (product_product.py:1246),
    /// `@api.readonly`.
    pub async fn action_open_documents(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `res = self.product_tmpl_id.action_open_documents()`
        let mut res = ret_object(
            recs.recs("product_tmpl_id").await?.call("action_open_documents", &[], &Object::new()).await?,
            "product.template.action_open_documents",
        )?;
        // Python: `res['context'].update({'default_res_model': self._name, 'default_res_id': self.id})`
        let mut context = res
            .get("context")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        context.insert("default_res_model".to_string(), v!(recs.model_name()));
        context.insert("default_res_id".to_string(), recs.get("id").await?);
        res.insert("context".to_string(), Value::Object(context));
        // Python: `res['domain'] = ['|', '&', ('res_model', '=', 'product.product'),
        //     ('res_id', '=', self.id), '&', ('res_model', '=', 'product.template'),
        //     ('res_id', '=', self.product_tmpl_id.id)]`
        let self_id = recs.get("id").await?;
        let template_id = recs.recs("product_tmpl_id").await?.get("id").await?;
        res.insert(
            "domain".to_string(),
            v!([
                "|",
                "&",
                v!(["res_model", "=", "product.product"]),
                v!(["res_id", "=", self_id]),
                "&",
                v!(["res_model", "=", "product.template"]),
                v!(["res_id", "=", template_id]),
            ]),
        );
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `action_open_packaging_barcodes(self)` (product_product.py:1258).
    pub async fn action_open_packaging_barcodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `action = self.env['ir.actions.act_window']._for_xml_id(
        //     'product.product_uom_action_view_list')`
        let mut action = ret_object(
            recs.model("ir.actions.act_window")
                .call("_for_xml_id", &[v!("product.product_uom_action_view_list")], &Object::new())
                .await?,
            "ir.actions.act_window._for_xml_id",
        )?;
        // Python: `action['domain'] = [('product_id', '=', self.id)]`
        let self_id = recs.get("id").await?;
        action.insert("domain".to_string(), v!([v!(["product_id", "=", self_id.clone()])]));
        // Python: `action['context'] = {'create': True, 'default_product_id': self.id,
        //     'product_ids': self.ids}`
        action.insert(
            "context".to_string(),
            vals! {
                "create": true,
                "default_product_id": self_id,
                "product_ids": rec_ids_value(recs)?,
            }
            .into(),
        );
        Ok(Ret::Value(Value::Object(action)))
    }
}
