//! Port of `odoo/addons/mail/__init__.py` (unit mail-hooks): the lifecycle
//! hook its manifest names — `post_init_hook: '_mail_post_init'` — plus the
//! module layout statements (the `from . import models/tools/wizard/
//! controllers` of the Python file are the `lib.rs` submodules of this crate).

use odoo::prelude::*;

use odoo_orm::addon::AddonHooks;
use odoo_orm::method::{BoxedMethod, Ret};
use odoo_orm::records::Records;

/// The lifecycle hooks the manifest of the addon names (`None` where it names
/// none): mail names `post_init_hook: '_mail_post_init'` and no pre-init or
/// uninstall hook.
pub fn hooks() -> AddonHooks {
    AddonHooks {
        pre_init: None,
        post_init: Some(_mail_post_init),
        uninstall: None,
    }
}

/// `_mail_post_init(env)` (mail/__init__.py:9): migrate the ICP-based mail
/// configuration to `mail.alias.domain`.
///
/// Python receives the `Environment`; the port passes an empty recordset
/// carrying the environment of the loading (`recs.env`).
pub fn _mail_post_init<'a>(env: &'a Records) -> BoxedMethod<'a> {
    Box::pin(async move {
        env.model("mail.alias.domain")
            .call("_migrate_icp_to_domain", &[], &Object::new())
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

    /// How many times the fixture's `_migrate_icp_to_domain` ran, and with
    /// which arguments.
    static MIGRATE_CALLS: Mutex<Vec<(Vec<Value>, Object)>> = Mutex::new(Vec::new());

    /// `_migrate_icp_to_domain(self)` (mail/models/mail_alias_domain.py:255),
    /// recording every call.
    fn fake_migrate_icp_to_domain<'a>(
        _recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async move {
            MIGRATE_CALLS.lock().unwrap().push((args.to_vec(), kwargs.clone()));
            Ok(Ret::None)
        })
    }

    /// A registry with the fake `mail.alias.domain`, on a null cursor: the
    /// hook flow runs without a database.
    fn fixture() -> Records {
        let mut registry = Registry::init("mail_hooks_db", Vec::new());
        let mut alias_domain = ModelClass::new("mail.alias.domain", ModelMeta::new("mail.alias.domain"));
        alias_domain.methods.insert(
            "_migrate_icp_to_domain".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_migrate_icp_to_domain",
                fake_migrate_icp_to_domain,
            )])),
        );
        registry.set_model("mail.alias.domain", Arc::new(alias_domain));
        let env = Environment::null_cursor(Arc::new(registry));
        env.model("mail.alias.domain")
    }

    #[test]
    fn test_manifest_names_post_init_only() {
        let hooks = hooks();
        assert!(hooks.post_init.is_some());
        assert!(hooks.pre_init.is_none());
        assert!(hooks.uninstall.is_none());
    }

    #[tokio::test]
    async fn test_mail_post_init_migrates_the_icps_to_the_alias_domain() {
        MIGRATE_CALLS.lock().unwrap().clear();
        let carrier = fixture();
        let hook = hooks().post_init.expect("the manifest names post_init_hook");
        hook(&carrier).await.unwrap();
        let calls = MIGRATE_CALLS.lock().unwrap();
        assert_eq!(calls.len(), 1, "_migrate_icp_to_domain() is called once");
        // `_migrate_icp_to_domain()` takes no argument
        assert!(calls[0].0.is_empty() && calls[0].1.is_empty());
    }
}
