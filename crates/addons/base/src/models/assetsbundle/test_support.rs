//! The fixtures of the asset-bundle unit tests: a detached environment (no
//! database) and, where the bundle urls are needed, the
//! `ir.asset._get_asset_bundle_url` method of `ir_asset.py` (unit base-mixins)
//! registered as a fixture -- it is the one-line Python method
//! `f'/web/assets/{unique}/{filename}'` (ir_asset.py:88-89).

use std::future::Future;
use std::sync::{Arc, Mutex};

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::registry::Registry;

/// The `#[tokio::test]` of the other units (this unit crate has no tokio
/// dev-dependency): the futures under test never yield (their async steps only
/// fail through the detached cursor), so one poll with a no-op waker is enough.
pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    match future.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => {
            panic!("the future under test yielded (no async runtime in this unit crate)")
        }
    }
}

odoo_orm::method! {
    /// Test fixture standing for `ir.asset._get_asset_bundle_url`
    /// (ir_asset.py:88): `return f'/web/assets/{unique}/{filename}'`.
    async fn _get_asset_bundle_url(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let filename = args.first().map(Value::to_string).unwrap_or_default();
        let unique = args.get(1).map(Value::to_string).unwrap_or_default();
        Ok(Ret::Value(Value::from(format!("/web/assets/{unique}/{filename}"))))
    }
}

/// `Environment::detached` over an empty registry: every ORM call fails, like
/// a cursor without a database, and the bundle code paths under test only
/// need the environment object itself.
pub(crate) fn detached_env() -> Environment {
    let registry = Registry::init("base-assets-unit-test", Vec::new());
    Environment::detached(Arc::new(registry))
}

/// The same, with the `ir.asset` fixture registered for `get_asset_url`.
pub(crate) fn env_with_ir_asset() -> Environment {
    let mut registry = Registry::init("base-assets-unit-test-ira", Vec::new());
    let mut class = ModelClass::new("ir.asset", ModelMeta::new("ir.asset"));
    class.methods.insert(
        "_get_asset_bundle_url".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new(
            "_get_asset_bundle_url",
            _get_asset_bundle_url,
        )])),
    );
    registry.set_model("ir.asset", Arc::new(class));
    Environment::detached(Arc::new(registry))
}

/// A `BundleRef` for the assets of the tests (the bundle fields the assets
/// reach through `self.bundle` in Python).
pub(crate) fn bundle_ref(env: &Environment, name: &str) -> super::BundleRef {
    super::BundleRef {
        env: env.clone(),
        name: name.to_string(),
        is_debug_assets: false,
        css_errors: Arc::new(Mutex::new(Vec::new())),
    }
}

/// The config is a process-wide singleton: the tests that mutate it hold this
/// lock for their duration (the `CONFIG_LOCK` pattern of the other units).
pub(crate) fn config_lock() -> std::sync::MutexGuard<'static, ()> {
    static CONFIG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    CONFIG_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
