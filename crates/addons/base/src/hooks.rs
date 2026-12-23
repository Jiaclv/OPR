//! Port of `odoo/addons/base/__init__.py` (unit base-hooks): the lifecycle
//! hook its manifest names — `post_init_hook: 'post_init'` — plus the module
//! layout statements (the `from . import models/report/wizard` of the Python
//! file are the `lib.rs` submodules of this crate).

use odoo::prelude::*;

use odoo_orm::addon::AddonHooks;
use odoo_orm::method::{BoxedMethod, Ret};
use odoo_orm::records::Records;

/// The lifecycle hooks the manifest of the addon names (`None` where it names
/// none): base names `post_init_hook: 'post_init'` and no pre-init or
/// uninstall hook.
pub fn hooks() -> AddonHooks {
    AddonHooks {
        pre_init: None,
        post_init: Some(post_init),
        uninstall: None,
    }
}

/// `post_init(env)` (base/__init__.py:9): rewrite the ICP's to force groups.
///
/// Python receives the `Environment`; the port passes an empty recordset
/// carrying the environment of the loading (`recs.env`).
pub fn post_init<'a>(env: &'a Records) -> BoxedMethod<'a> {
    Box::pin(async move {
        env.model("ir.config_parameter")
            .call("init", &[], &vals! {"force": v!(true)})
            .await?;
        Ok(Ret::None)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use odoo_orm::environments::Environment;
    use odoo_orm::method::{Method, MethodCtx};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The kwargs of every `ir.config_parameter.init` call of the fixtures.
    static INIT_CALLS: Mutex<Vec<Object>> = Mutex::new(Vec::new());

    /// `init(self, force=False)` (base/models/ir_config_parameter.py:51),
    /// recording the kwargs of each call.
    fn fake_init<'a>(
        _recs: &'a Records,
        _args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async move {
            INIT_CALLS.lock().unwrap().push(kwargs.clone());
            Ok(Ret::None)
        })
    }

    /// A registry with the fake `ir.config_parameter`, on a null cursor: the
    /// hook flow runs without a database.
    fn fixture() -> Records {
        let mut registry = Registry::init("base_hooks_db", Vec::new());
        let mut config_parameter =
            ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        config_parameter.methods.insert(
            "init".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("init", fake_init)])),
        );
        registry.set_model("ir.config_parameter", Arc::new(config_parameter));
        let env = Environment::null_cursor(Arc::new(registry));
        env.model("ir.config_parameter")
    }

    #[test]
    fn test_manifest_names_post_init_only() {
        let hooks = hooks();
        assert!(hooks.post_init.is_some());
        assert!(hooks.pre_init.is_none());
        assert!(hooks.uninstall.is_none());
    }

    #[tokio::test]
    async fn test_post_init_inits_the_config_parameters_with_force() {
        INIT_CALLS.lock().unwrap().clear();
        let carrier = fixture();
        let hook = hooks().post_init.expect("the manifest names post_init_hook");
        hook(&carrier).await.unwrap();
        let calls = INIT_CALLS.lock().unwrap();
        assert_eq!(calls.len(), 1, "init() is called once");
        assert_eq!(
            calls[0].get("force").map(Value::is_truthy),
            Some(true),
            "init(force=True)"
        );
    }
}
