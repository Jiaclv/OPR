//! Port of `odoo/addons/product/models/ir_attachment.py` (unit
//! product-mdl-ir_attachment): the `IrAttachment` extension of `ir.attachment`
//! creating a `product.document` for the attachments added in the products
//! chatters.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{db_id, ret_records};

/// `class IrAttachment(models.Model)` (ir_attachment.py:6): `_inherit =
/// 'ir.attachment'`.
pub struct IrAttachment;

impl ModelDef for IrAttachment {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'ir.attachment'`, no `_name`: a pure extension.
        ModelMeta::extending(&["ir.attachment"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
        ]
    }
}

method! {
    /// `create(vals_list)` (ir_attachment.py:10), `@api.model_create_multi`:
    /// create a `product.document` for the attachments added in the products
    /// chatters.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let attachments = ret_records(cx.call_super(recs, args, kwargs).await?, "ir.attachment.create")?;
        if !recs
            .env()
            .context()
            .get("disable_product_documents_creation")
            .map(Value::is_truthy)
            .unwrap_or(false)
        {
            // Python: `attachments.filtered(lambda attachment:
            //     attachment.res_model in ('product.product', 'product.template')
            //     and not attachment.res_field)`
            let product_attachments = attachments
                .filtered(|attachment| {
                    Box::pin(async move {
                        let res_model = attachment.get("res_model").await?;
                        let res_field = attachment.get("res_field").await?;
                        let on_product = res_model.as_str() == Some("product.product")
                            || res_model.as_str() == Some("product.template");
                        Ok(on_product && !res_field.is_truthy())
                    })
                })
                .await?;
            if !product_attachments.is_empty() {
                let mut vals_list = Vec::with_capacity(product_attachments.len());
                for attachment in product_attachments.iter() {
                    vals_list.push(vals! {"ir_attachment_id": db_id(&attachment.id()?)?});
                }
                // `self.env['product.document'].sudo().create([...])` — through
                // the method chain, as product.document overrides create()
                recs.model("product.document").sudo(true).call(
                    "create",
                    &[Value::from_vec(vals_list.into_iter().map(Value::Object).collect::<Vec<_>>())],
                    &Object::new(),
                ).await?;
            }
        }
        Ok(attachments.into())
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
    use odoo_orm::method::Ret;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    /// Install the base method chains on a class, then prepend the unit's
    /// methods (most-derived first), like the registry composition does.
    /// (The grouping is a `Vec`: `indexmap` is not a dependency of this crate.)
    fn install_base_methods(mut class: ModelClass) -> ModelClass {
        let mut all: Vec<Method> = IrAttachment.methods();
        all.extend(odoo_orm::models::base_model_methods());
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
        class
    }

    /// A registry with bare `ir.attachment` and `product.document` classes on
    /// the null cursor (every statement succeeds, no row comes back). The
    /// log-access columns are skipped (`log_access = False`): the composed
    /// registry adds them to every real model, the fixture does not.
    fn test_env() -> Environment {
        let mut registry = Registry::init("product_ir_attachment", Vec::new());
        let mut attachment = ModelClass::new("ir.attachment", {
            let mut meta = ModelMeta::new("ir.attachment");
            meta.log_access = false;
            meta
        });
        for field in [
            FieldDef::id(),
            FieldDef::char("res_model"),
            FieldDef::integer("res_id"),
            FieldDef::char("res_field"),
        ] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("ir.attachment", &name);
            attachment.fields.insert(name, field);
        }
        registry.set_model("ir.attachment", Arc::new(install_base_methods(attachment)));
        let mut document = ModelClass::new("product.document", {
            let mut meta = ModelMeta::new("product.document");
            meta.log_access = false;
            meta
        });
        document.fields.insert("id".to_string(), FieldDef::id());
        registry.set_model("product.document", Arc::new(install_base_methods(document)));
        // the model lookups the base create / default machinery makes
        // (`ir.default._get_model_defaults` is an ir.default model method, not
        // a BaseModel one — the fixture returns no defaults)
        for model in ["ir.default"] {
            let mut class = ModelClass::new(model, {
                let mut meta = ModelMeta::new(model);
                meta.log_access = false;
                meta
            });
            class.fields.insert("id".to_string(), FieldDef::id());
            let mut class = install_base_methods(class);
            class.methods.insert(
                "_get_model_defaults".to_string(),
                Arc::new(MethodChain::from_methods(vec![Method::new(
                    "_get_model_defaults",
                    fixture_get_model_defaults,
                )
                .model()])),
            );
            registry.set_model(model, Arc::new(class));
        }
        Environment::null_cursor(Arc::new(registry))
    }

    // `ir.default._get_model_defaults(model_name)` fixture: no defaults.
    method! {
        async fn fixture_get_model_defaults(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _model_name: Value = p.get("model_name", Value::Null)?;
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(Value::Object(Object::new())))
        }
    }

    #[tokio::test]
    async fn test_create_runs_the_extension_over_the_base_create() {
        let env = test_env();
        let recs = env.model("ir.attachment");
        // the extension create is the most-derived implementation of the chain
        let chain = recs.class().method_chain("create").unwrap().clone();
        assert_eq!(chain.get(0).unwrap().name, "create");
        assert!(chain.len() >= 2);
        let ret = recs
            .call(
                "create",
                &[Value::from_vec(vec![
                    Value::Object(vals! {"res_model": "product.product", "res_id": 42}),
                ])],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Records(attachments) = ret else {
            panic!("create did not return a recordset");
        };
        assert_eq!(attachments.model_name(), "ir.attachment");
    }

    #[tokio::test]
    async fn test_create_skipped_when_disabled_in_context() {
        let env = test_env();
        // the context flag short-circuits the product.document creation
        recs_with_context(&env)
            .call(
                "create",
                &[Value::from_vec(vec![Value::Object(vals! {"res_model": "product.product"})])],
                &Object::new(),
            )
            .await
            .unwrap();
    }

    /// `self.with_context(disable_product_documents_creation=True)`.
    fn recs_with_context(env: &Environment) -> Records {
        env.model("ir.attachment").with_context(vals! {"disable_product_documents_creation": true})
    }

    /// A db id travels as an integer value (the `ir_attachment_id` vals).
    #[test]
    fn test_db_id_of_value() {
        assert_eq!(db_id(&Id::Db(7)).unwrap(), 7);
        assert!(db_id(&Id::New(Default::default())).is_err());
    }
}
