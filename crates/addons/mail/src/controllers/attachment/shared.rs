//! Shared plumbing of the mail controllers unit: the `Value`-boundary
//! helpers the dynamic calls need (recordsets returned by a model method
//! cross as ids — ORM contract §14) and the route-builder helpers the
//! controller files use (`docs/HTTP_DESIGN.md` §3).
//!
//! Python reaches everything through the `request` global and the decorated
//! methods; the port passes the [`Request`] explicitly and wraps the endpoint
//! functions into [`Handler`]s by hand.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Handler, Route, RouteArgs, RoutingOpts};

use crate::tools::discuss::StoreHandle;

/// The endpoint of one `@route` method, as a [`Handler`]: the plain wrapper
/// the `http_route!` macro builds around an `async fn(req, args)` body. The
/// call sites pass the digest-controller closure shape:
///
/// ```ignore
/// endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { handler(req, args).await }))
/// ```
pub fn endpoint_of(
    body: impl for<'a> Fn(&'a Request, RouteArgs) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>>
        + Send
        + Sync
        + 'static,
) -> Handler {
    Arc::new(body)
}

/// The `as_dict` serialization of a store, as a `Send` future.
///
/// The discuss snapshot's `as_dict` holds the version `MutexGuard` across
/// `get_formatted_version(...).await`, which makes the future `!Send` — and
/// an HTTP handler future must be `Send`. The only `!Send` value involved is
/// that guard: it lives inside one future (Rust polls a future from one task,
/// one poll at a time) over a `std::sync::Mutex` whose lock is taken and
/// released inside the same call. The wrapper below makes that explicit; the
/// integrator should make `as_dict` itself `Send` (release the lock before
/// the await, or clone the version out), then this helper folds back into a
/// plain `store.as_dict()` call (see the status file).
pub async fn store_as_dict(store: &StoreHandle) -> OdooResult<Value> {
    SendFuture(store.as_dict()).await
}

/// The `Send` bridge of [`store_as_dict`].
struct SendFuture<F>(F);

impl<F: Future> Future for SendFuture<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> {
        // the inner future is `Unpin` in practice (an `async` block); the
        // projection through the pin is the plain `get_mut` of the wrapper
        let inner = unsafe { self.map_unchecked_mut(|wrapper| &mut wrapper.0) };
        inner.poll(cx)
    }
}

// See [`store_as_dict`]: the guard crosses the await, one poll at a time.
unsafe impl<F: Future> Send for SendFuture<F> {}

/// The `route` decorator with its `route_wrapper`, by hand: the kwargs filter
/// of the wrapper is inlined here and the `Route` is built with the shim's
/// own [`route`] (the sanitization of the decorator).
///
/// `accepted` is the parameter list of the Python method
/// (`filter_kwargs(endpoint, params)`): `None` for a method taking a `**kw`
/// (everything is kept), `Some(&[])` for a method taking no parameter at all
/// (everything is dropped with the warning).
pub fn make_route(
    paths: &'static [&'static str],
    routing: RoutingOpts,
    accepted: Option<&'static [&'static str]>,
    fname: &'static str,
    endpoint: Handler,
) -> Vec<Route> {
    let handler: Handler = Arc::new(move |req: &Request, mut args: RouteArgs| {
        if let Some(accepted) = accepted {
            // Python: `params = filter_kwargs(endpoint, params)` — only the
            // declared parameters reach the method, the others are dropped
            // with the route_wrapper warning.
            let mut params_ok = Object::new();
            let mut params_ko: Vec<String> = Vec::new();
            for (key, value) in std::mem::take(&mut args.kwargs) {
                if accepted.contains(&key.as_str()) {
                    params_ok.insert(key, value);
                } else {
                    params_ko.push(key);
                }
            }
            if !params_ko.is_empty() {
                odoo::netsvc::Logger::new("odoo.http")
                    .warning(format!("{fname} called ignoring args {params_ko:?}"));
            }
            args.kwargs = params_ok;
        }
        endpoint(req, args)
    });
    odoo_http::routing_map::route(paths, routing, handler)
}

/// `int(value)` on a decimal string (`ValueError` → internal error, like the
/// Python `int()` in a handler).
pub fn py_int(value: &Value) -> OdooResult<i64> {
    value.to_i64().ok_or_else(|| {
        OdooError::internal(format!("invalid literal for int() with base 10: {}", value.py_repr()))
    })
}

/// What a model call returned (`Ret` → `Value`), for the dynamic calls whose
/// result is used as a value (`Ret::None` reads as the falsy `False`).
pub fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// What a model call returned as a dict (`Ret` → `Object`).
pub fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(Value::Object(object)) => Ok(object),
        Ret::Value(other) => Err(OdooError::internal(format!(
            "{what} did not return a dict, got {}",
            other.type_name()
        ))),
        Ret::None => Err(OdooError::internal(format!("{what} returned None, expected a dict"))),
        Ret::Records(_) => {
            Err(OdooError::internal(format!("{what} returned a recordset, expected a dict")))
        }
    }
}

/// The recordset a dynamic-call result stands for: `Ret::Records` as itself,
/// an id or a list of ids browsed on ``model``, anything falsy as an empty
/// recordset (Python reads falsy results as the empty recordset).
pub fn ret_to_recs(ret: Ret, env: &Environment, model: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::Value(value) => Ok(env.model(model).browse(ids_of_value(&value)?)),
        Ret::None => Ok(env.model(model).browse(())),
    }
}

/// The record ids a `Value` stands for (an id, a list of ids, or anything
/// falsy for none).
pub fn ids_of_value(value: &Value) -> OdooResult<Vec<Id>> {
    let mut ids = Vec::new();
    match value {
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            for item in items.as_slice().unwrap_or(&[]) {
                ids.push(Id::from_value(item)?);
            }
        }
        value if value.is_truthy() => ids.push(Id::from_value(value)?),
        _ => {}
    }
    Ok(ids)
}

/// The ids of a recordset as the `Value` a dynamic call or a context carries
/// (an empty recordset gives `False`, like a falsy Python recordset).
pub fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(id.to_value());
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The Python `==` of recordsets: same model, same ids as *sets* (the port's
/// `PartialEq` is stricter — same environment and the same order); `!=` is
/// its negation.
pub fn recs_eq(a: &Records, b: &Records) -> bool {
    use std::collections::HashSet;
    a.model_name() == b.model_name()
        && a.ids().iter().collect::<HashSet<_>>() == b.ids().iter().collect::<HashSet<_>>()
}

/// `user, guest = request.env["res.users"]._get_current_persona()`:
/// the two recordsets of the current persona (a logged in user or a guest).
///
/// The Python method returns a tuple of two recordsets; a tuple of recordsets
/// cannot cross a dynamic `Records::call` (the ORM contract carries values,
/// and ids would lose the model of each element), so the persona fetch waits
/// for the res.users port to define the convention.
pub async fn current_persona(_env: &Environment) -> OdooResult<(Records, Records)> {
    todo!(
        "TODO(port): attachment.py:72 res.users._get_current_persona returns a \
         (user, guest) recordset tuple that cannot cross a dynamic call (unit base-res-users)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `py_int`: the decimal strings parse, the others raise the `ValueError`
    /// of the Python `int()`.
    #[test]
    fn test_py_int() {
        assert_eq!(py_int(&v!(7)).unwrap(), 7);
        assert_eq!(py_int(&v!("42")).unwrap(), 42);
        assert_eq!(py_int(&v!(true)).unwrap(), 1);
        let err = py_int(&v!("abc")).unwrap_err();
        assert!(err.to_string().contains("invalid literal for int()"), "{err}");
    }

    /// `ret_to_recs`: recordsets pass through, ids are browsed, falsy values
    /// give the empty recordset.
    #[test]
    fn test_ret_to_recs() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_ctl_shared", Vec::new());
        let class = odoo_orm::model_class::ModelClass::new(
            "mail.guest",
            odoo_orm::model_class::ModelMeta::new("mail.guest"),
        );
        registry.set_model("mail.guest", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let empty = env.model("mail.guest");
        assert_eq!(ret_to_recs(Ret::Records(empty.clone()), &env, "mail.guest").unwrap(), empty);
        assert_eq!(ret_to_recs(Ret::None, &env, "mail.guest").unwrap(), empty);
        let browsed = ret_to_recs(Ret::Value(v!(7)), &env, "mail.guest").unwrap();
        assert_eq!(browsed.ids(), &[Id::Db(7)]);
        let browsed = ret_to_recs(Ret::Value(v!([7, 9])), &env, "mail.guest").unwrap();
        assert_eq!(browsed.ids(), &[Id::Db(7), Id::Db(9)]);
        assert_eq!(ret_to_recs(Ret::Value(v!(false)), &env, "mail.guest").unwrap(), empty);
    }

    /// `recs_eq`: same model and the same ids as a set; `rec_ids_value` of an
    /// empty recordset is the falsy `False`.
    #[test]
    fn test_recs_eq_and_rec_ids_value() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_ctl_shared_eq", Vec::new());
        let class = odoo_orm::model_class::ModelClass::new(
            "mail.guest",
            odoo_orm::model_class::ModelMeta::new("mail.guest"),
        );
        registry.set_model("mail.guest", Arc::new(class));
        let class = odoo_orm::model_class::ModelClass::new(
            "mail.message",
            odoo_orm::model_class::ModelMeta::new("mail.message"),
        );
        registry.set_model("mail.message", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let a = env.model("mail.guest").browse(7);
        let b = env.model("mail.guest").browse(9);
        assert!(recs_eq(&a, &a));
        assert!(!recs_eq(&a, &b));
        assert!(!recs_eq(&a, &env.model("mail.message").browse(7)));
        assert_eq!(rec_ids_value(&env.model("mail.guest").browse(())).unwrap(), v!(false));
        // `record.ids` is always a list
        assert_eq!(rec_ids_value(&a).unwrap(), v!([7]));
    }

    /// `ids_of_value`: an id, a list of ids, anything falsy for none.
    #[test]
    fn test_ids_of_value() {
        let registry = odoo_orm::registry::Registry::init("test_db_ctl_shared_ids", Vec::new());
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let _ = &env;
        assert_eq!(ids_of_value(&v!(3)).unwrap().len(), 1);
        assert_eq!(ids_of_value(&v!([3, 4])).unwrap().len(), 2);
        assert!(ids_of_value(&v!(false)).unwrap().is_empty());
        assert!(ids_of_value(&null).unwrap().is_empty());
    }

    /// `ret_value` / `ret_object`: the shapes a dynamic call may return.
    #[test]
    fn test_ret_helpers() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_ctl_ret", Vec::new());
        let class = odoo_orm::model_class::ModelClass::new(
            "mail.guest",
            odoo_orm::model_class::ModelMeta::new("mail.guest"),
        );
        registry.set_model("mail.guest", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        assert_eq!(ret_value(Ret::None, "x").unwrap(), v!(false));
        assert_eq!(ret_value(Ret::Value(v!(3)), "x").unwrap(), v!(3));
        assert!(ret_value(Ret::Records(env.model("mail.guest")), "x").is_err());
        assert!(ret_object(Ret::Value(v!({"a": 1})), "x").is_ok());
        assert!(ret_object(Ret::Value(v!(3)), "x").is_err());
    }
}
