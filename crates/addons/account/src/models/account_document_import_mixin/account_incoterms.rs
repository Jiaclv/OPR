//! Port of `odoo/addons/account/models/account_incoterms.py`
//! (unit account-mdl-account_document_import_mixin).

use odoo::prelude::*;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;

/// `account.incoterms` (a `models.Model`): the Incoterms standard rules of
/// sale contracts.
pub struct AccountIncoterms;

impl ModelDef for AccountIncoterms {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.incoterms").description("Incoterms")
        // Python also carries `_rec_names_search = ('name', 'code')`: the
        // model description has no slot for it yet (same as `res.country`,
        // unit base-res-company).
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name")
                .string("Name")
                .required(true)
                .translate(true)
                .help("Incoterms are series of sales terms. They are used to divide transaction costs and \
                       responsibilities between buyer and seller and reflect state-of-the-art transportation \
                       practices."),
            FieldDef::char("code")
                .string("Code")
                .size(3)
                .required(true)
                .help("Incoterm Standard Code"),
            FieldDef::boolean("active")
                .string("Active")
                .default(v!(true))
                .help("By unchecking the active field, you may hide an INCOTERM you will not use."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_compute_display_name", _compute_display_name).depends(&["code"])]
    }
}

method! {
    /// `_compute_display_name(self)` (account_incoterms.py:23):
    /// `display_name = '%s%s' % (incoterm.code and '[%s] ' % incoterm.code or '', incoterm.name)`.
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for incoterm in recs.iter() {
            // Python: incoterm.code and '[%s] ' % incoterm.code or ''
            let code = incoterm.get("code").await?;
            let prefix = if code.is_truthy() { format!("[{}] ", code.to_string()) } else { String::new() };
            let name = incoterm.get("name").await?.to_string();
            incoterm.set("display_name", Value::from(format!("{prefix}{name}"))).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::models::base_model_methods;
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    fn test_env() -> Environment {
        let mut class = ModelClass::new("account.incoterms", ModelMeta::new("account.incoterms"));
        class.fields.insert("id".into(), defined("account.incoterms", FieldDef::id()));
        class.fields.insert(
            "name".into(),
            defined("account.incoterms", FieldDef::char("name")),
        );
        class.fields.insert(
            "code".into(),
            defined("account.incoterms", FieldDef::char("code")),
        );
        class.fields.insert(
            "display_name".into(),
            defined("account.incoterms", FieldDef::char("display_name")),
        );
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in AccountIncoterms.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, chain) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(chain)));
        }
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.incoterms", Arc::new(class));
        Environment::detached(Arc::new(registry))
    }

    #[tokio::test]
    async fn test_compute_display_name() {
        let env = test_env();
        let incoterm = env.model("account.incoterms").new_record(
            vals! {"code": "EXW", "name": "Ex Works"},
            None,
            None,
        ).await.unwrap();
        incoterm.call("_compute_display_name", &[], &Object::new()).await.unwrap();
        assert_eq!(incoterm.get("display_name").await.unwrap().to_string(), "[EXW] Ex Works");

        // an unset code contributes nothing (Python: code and ... or '')
        let incoterm = env.model("account.incoterms").new_record(
            vals! {"code": Value::Bool(false), "name": "Ex Works"},
            None,
            None,
        ).await.unwrap();
        incoterm.call("_compute_display_name", &[], &Object::new()).await.unwrap();
        assert_eq!(incoterm.get("display_name").await.unwrap().to_string(), "Ex Works");
    }

    #[tokio::test]
    async fn test_compute_display_name_runs_through_the_registry() {
        let env = test_env();
        let incoterms = env.model("account.incoterms").browse([Id::Db(1)]);
        // the compute method is registered with its @api.depends('code'), in
        // front of the base `_compute_display_name`
        let chain = incoterms.class().method_chain("_compute_display_name").unwrap();
        assert_eq!(chain.len(), 2);
        assert_eq!(chain.get(0).unwrap().flags.depends, vec!["code".to_string()]);
    }
}
