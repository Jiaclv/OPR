//! Port of `odoo/addons/product/models/product_document.py` (unit
//! product-mdl-ir_attachment): `ProductDocument` (`product.document`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class ProductDocument(models.Model)` (product_document.py:8).
pub struct ProductDocument;

impl ModelDef for ProductDocument {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.document") // _name
            .description("Product Document") // _description
            // `_inherits = {'ir.attachment': 'ir_attachment_id'}`
            .inherits(&[("ir.attachment", "ir_attachment_id")])
            .order("sequence, name") // _order
        // `_access_domain_heavy = True` has no ModelMeta slot yet (the ORM
        // reads the class attribute with a `False` default; see the status
        // file)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("ir_attachment_id", "ir.attachment")
                .string("Related attachment")
                .required(true)
                .index(true)
                .ondelete("cascade"),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::integer("sequence").default(v!(10)),
            // Python leaves the relation implicit; the setup computes it as
            // '%s_%s_rel' % sorted(product_document, product_template_attribute_value)
            FieldDef::many2many(
                "variant_attribute_value_ids",
                "product.template.attribute.value",
                "product_document_product_template_attribute_value_rel",
                "product_document_id",
                "product_template_attribute_value_id",
            )
            .compute("_compute_variant_attribute_value_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('res_model', 'res_id')
            Method::new("_compute_variant_attribute_value_ids", _compute_variant_attribute_value_ids)
                .depends(&["res_model", "res_id"]),
            // @api.onchange('url')
            Method::new("_onchange_url", _onchange_url).onchange(&["url"]),
            // === CRUD METHODS ===
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("copy_data", copy_data),
            Method::new("unlink", unlink),
        ]
    }
}

method! {
    /// `_compute_variant_attribute_value_ids(self)` (product_document.py:32),
    /// `@api.depends('res_model', 'res_id')`.
    pub async fn _compute_variant_attribute_value_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `Product = self.env['product.product']`
        //         `self.variant_attribute_value_ids = False`
        recs.set("variant_attribute_value_ids", Value::Bool(false)).await?;
        for document in recs.iter() {
            let res_model = document.get("res_model").await?;
            let res_id = document.get("res_id").await?;
            if res_model.as_str() == Some("product.product") && res_id.is_truthy() {
                let product = recs
                    .model("product.product")
                    .browse(vec![odoo_orm::identifiers::Id::Db(res_id.to_i64().unwrap_or_default())]);
                let ptav_ids = product.recs("product_template_attribute_value_ids").await?;
                document.set("variant_attribute_value_ids", super::rec_ids_value(&ptav_ids)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_url(self)` (product_document.py:41), `@api.onchange('url')`.
    pub async fn _onchange_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for attachment in recs.iter() {
            let url = attachment.get("url").await?;
            if attachment.get("type").await?.as_str() == Some("url") && url.is_truthy() {
                let url = url.to_string();
                // Python: `not attachment.url.startswith(('https://', 'http://', 'ftp://'))`
                if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("ftp://")) {
                    return Err(OdooError::validation(format!(
                        "Please enter a valid URL.\nExample: https://www.odoo.com\n\nInvalid URL: {url}"
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (product_document.py:53),
    /// `@api.model_create_multi`: run the base create with the flag keeping
    /// `ir.attachment.create` from creating a product document in turn.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // Python: `super(ProductDocument, self.with_context(
        //     disable_product_documents_creation=True)).create(vals_list)`
        let with_context = recs.with_context(vals! {"disable_product_documents_creation": true});
        cx.call_super(&with_context, args, kwargs).await
    }
}

method! {
    /// `copy_data(self, default=None)` (product_document.py:59): copy the
    /// attachment with the no-document flags, keeping the attachment fields of
    /// the defaults for it.
    pub async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let vals_list = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(vals_list) => vals_list,
            _ => return Err(OdooError::internal("copy_data did not return a list of values")),
        };
        // Python: `ir_default = {field: default[field] for field in default
        //                      if field in ir_fields}` — the fields of
        // `ir.attachment` only
        let ir_fields: Vec<String> = recs.model("ir.attachment").class().fields.keys().cloned().collect();
        let mut ir_default: Option<Object> = None;
        if let Some(default) = &default {
            if !default.is_empty() {
                let mut filtered = Object::new();
                for (field, value) in default {
                    if ir_fields.iter().any(|name| name == field) {
                        filtered.insert(field.clone(), value.clone());
                    }
                }
                ir_default = Some(filtered);
            }
        }
        let ir_default = match ir_default {
            Some(values) => Value::Object(values),
            None => Value::Null,
        };
        // Python: `for document, vals in zip(self, vals_list):`
        let rows = vals_list.as_slice().unwrap_or_default().to_vec();
        let mut vals_list = rows;
        for (index, document) in recs.iter().enumerate() {
            let Some(Value::Object(vals)) = vals_list.get_mut(index) else { continue };
            let attachment = document
                .recs("ir_attachment_id").await?
                .with_context(vals! {"no_document": true, "disable_product_documents_creation": true});
            let copied = super::ret_records(
                attachment.call("copy", &[ir_default.clone()], &Object::new()).await?,
                "ir.attachment.copy",
            )?;
            vals.insert("ir_attachment_id".to_string(), copied.id()?.to_value());
        }
        Ok(Ret::Value(Value::from_vec(vals_list)))
    }
}

method! {
    /// `unlink(self)` (product_document.py:72): delete the documents and then
    /// their attachments (`return res and attachments.unlink()`).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let attachments = recs.recs("ir_attachment_id").await?;
        let res = cx.call_super(recs, args, kwargs).await?;
        if matches!(&res, Ret::Value(value) if value.is_truthy()) {
            return attachments.call("unlink", &[], &Object::new()).await;
        }
        Ok(res)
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
    use odoo_orm::method::{MethodFn, MethodCtx};
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of the model.
    fn fn_of(name: &str) -> MethodFn {
        ProductDocument.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// A fresh `MethodCtx` positioned on a single-method chain: enough for the
    /// method bodies that never call `super()`.
    fn no_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }

    /// The meta, fields and methods of the class match the Python file.
    #[test]
    fn test_meta_fields_and_methods_match_the_python_definitions() {
        let def = ProductDocument;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.document"));
        assert_eq!(meta.description.as_deref(), Some("Product Document"));
        assert_eq!(meta.order.as_deref(), Some("sequence, name"));
        assert_eq!(
            meta.inherits,
            vec![("ir.attachment".to_string(), "ir_attachment_id".to_string())]
        );

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["ir_attachment_id", "active", "sequence", "variant_attribute_value_ids"]);
        let attachment_id = fields.iter().find(|f| f.name == "ir_attachment_id").unwrap();
        assert_eq!(attachment_id.required, Some(true));
        assert_eq!(attachment_id.string.as_deref(), Some("Related attachment"));

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_variant_attribute_value_ids",
                "_onchange_url",
                "create",
                "copy_data",
                "unlink",
            ]
        );
        let create = methods.iter().find(|m| m.name == "create").unwrap();
        assert!(create.flags.create_multi);
        let onchange = methods.iter().find(|m| m.name == "_onchange_url").unwrap();
        assert_eq!(onchange.flags.onchange, vec!["url"]);
        let compute = methods.iter().find(|m| m.name == "_compute_variant_attribute_value_ids").unwrap();
        assert_eq!(compute.flags.depends, vec!["res_model", "res_id"]);
    }

    /// A registry with a bare `product.document` on the null cursor.
    fn test_env() -> Environment {
        let mut registry = Registry::init("product_document_test", Vec::new());
        let mut class = ModelClass::new("product.document", ProductDocument.meta());
        for field in [FieldDef::id(), FieldDef::char("type"), FieldDef::char("url")] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.document", &name);
            class.fields.insert(name, field);
        }
        registry.set_model("product.document", Arc::new(class));
        Environment::null_cursor(Arc::new(registry))
    }

    #[tokio::test]
    async fn test_onchange_url_rejects_invalid_urls() {
        let env = test_env();
        let recs = env.model("product.document").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"type": "url", "url": "www.odoo.com"}, false).await.unwrap();
        let err = fn_of("_onchange_url")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap_err();
        assert!(
            format!("{err}")
                .contains("Please enter a valid URL.\nExample: https://www.odoo.com\n\nInvalid URL: www.odoo.com"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn test_onchange_url_accepts_valid_schemes() {
        let env = test_env();
        for url in ["https://www.odoo.com", "http://www.odoo.com", "ftp://files.example.com/x"] {
            let recs = env.model("product.document").browse(vec![Id::Db(1)]);
            recs.update_cache(vals! {"type": "url", "url": url}, false).await.unwrap();
            fn_of("_onchange_url")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        }
        // a non-url attachment is not checked
        let recs = env.model("product.document").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"type": "binary", "url": "not-a-url"}, false).await.unwrap();
        fn_of("_onchange_url")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
    }
}
