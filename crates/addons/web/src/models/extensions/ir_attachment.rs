//! Port of `odoo/addons/web/models/ir_attachment.py` (unit web-extensions).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `ir.attachment` extension (`models.Model`, `_inherit = 'ir.attachment'`).
pub struct IrAttachment;

impl ModelDef for IrAttachment {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.attachment"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("web_create_image_variants", web_create_image_variants).model()]
    }
}

odoo_orm::method! {
    /// `web_create_image_variants(self, variants)` (ir_attachment.py:10):
    /// create linked image variants in batch using `create_unique`.
    async fn web_create_image_variants(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let variants: Vec<Value> = p.get("variants", Vec::new())?;
        p.done()?;

        let mut ids: Vec<Value> = Vec::new();
        let mut main_attachment_id: Value = v!(false);

        for variant in &variants {
            let values_list = variant
                .get("images")
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            if values_list.is_empty() {
                continue;
            }

            let mut resized_attachment_id: Value = v!(false);

            for vals in &values_list {
                let mut values = vals.as_object().cloned().ok_or_else(|| {
                    OdooError::internal("web_create_image_variants: variant values must be dicts")
                })?;
                values.insert("res_model".to_string(), v!("ir.attachment"));
                values.insert(
                    "res_id".to_string(),
                    if resized_attachment_id.is_truthy() {
                        resized_attachment_id.clone()
                    } else {
                        main_attachment_id.clone()
                    },
                );

                // created_ids = self.create_unique([values])
                let created_ids = match recs
                    .call("create_unique", &[Value::from_vec([Value::Object(values)])], &Object::new())
                    .await?
                {
                    Ret::Records(records) => records,
                    Ret::Value(value) if value.is_truthy() => {
                        // a `Value` cannot carry a recordset: ids
                        recs.env()
                            .model(recs.model_name())
                            .browse(value.to_ids().unwrap_or_default())
                    }
                    _ => recs.env().model(recs.model_name()).browse(()),
                };
                let attachment_id = match created_ids.id() {
                    Ok(id) => id.to_value(),
                    Err(_) => v!(false),
                };
                ids.push(attachment_id.clone());

                resized_attachment_id = attachment_id.clone();
                if !main_attachment_id.is_truthy() {
                    main_attachment_id = attachment_id;
                }
            }
        }

        Ok(Ret::Value(Value::from_vec(ids)))
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrAttachment)]
}
