//! Port of `odoo/addons/product/models/uom_uom.py` (unit
//! product-mdl-product_template_attribute_line): `UomUom` — the
//! `_inherit = 'uom.uom'` extension of the product addon.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{DomainSpec, FieldDef};
use odoo_orm::method;
use odoo_orm::method::{BoxedMethod, Method, MethodCtx, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `class UomUom(models.Model)` (uom_uom.py:8).
pub struct UomUom;

/// The `_domain_product_uoms` function of the Python module, the `domain` of
/// the `product_uom_ids` field.
pub(crate) fn domain_product_uoms<'a>(
    recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx,
) -> BoxedMethod<'a> {
    Box::pin(async move {
        let context = recs.env().context();
        let mut domain = Vec::new();
        // Python: `if self.env.context.get("product_id"):`
        if let Some(product_id) = context.get("product_id").filter(|value| value.is_truthy()) {
            domain.push(Domain::condition("product_id", "=", product_id.clone()));
        }
        // Python: `if self.env.context.get("product_ids"):`
        if let Some(product_ids) = context.get("product_ids").filter(|value| value.is_truthy()) {
            domain.push(Domain::condition("product_id", "in", product_ids.clone()));
        }
        // Python: `return Domain.OR(domain) if domain else Domain.TRUE`
        let domain = if domain.is_empty() { Domain::true_() } else { Domain::or_all(domain) };
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    })
}

impl ModelDef for UomUom {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'uom.uom'`, no `_name`: a pure extension.
        ModelMeta::extending(&["uom.uom"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::one2many("product_uom_ids", "product.uom", "uom_id")
                .string("Barcodes")
                .domain(DomainSpec::Callable(Arc::new(domain_product_uoms))),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("action_open_packaging_barcodes", action_open_packaging_barcodes)]
    }
}

method! {
    /// `action_open_packaging_barcodes(self)` (uom_uom.py:21).
    pub async fn action_open_packaging_barcodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `domain = Domain('uom_id', '=', self.id)`
        let self_id = recs.get("id").await?;
        let mut domain = Domain::condition("uom_id", "=", self_id.clone());
        // Python: `if product_ids := self.env.context.get('product_ids'):
        //     domain = Domain.AND([domain, Domain('product_id', 'in', product_ids)])`
        if let Some(product_ids) = recs.env().context().get("product_ids").filter(|value| value.is_truthy()) {
            domain = Domain::and_all([domain, Domain::condition("product_id", "in", product_ids.clone())]);
        }
        // Python: `action = self.env['ir.actions.act_window']._for_xml_id(
        //     'product.product_uom_action_view_list')`
        let mut action = super::ret_object(
            recs.model("ir.actions.act_window")
                .call("_for_xml_id", &[v!("product.product_uom_action_view_list")], &Object::new())
                .await?,
            "ir.actions.act_window._for_xml_id",
        )?;
        action.insert("domain".to_string(), Value::from_vec(domain.iter_legacy()));
        // Python: `action['context'] = {**self.env.context, 'default_uom_id': self.id}`
        let mut context = recs.env().context().clone();
        context.insert("default_uom_id".to_string(), self_id);
        action.insert("context".to_string(), Value::Object(context));
        Ok(Ret::Value(Value::Object(action)))
    }
}
