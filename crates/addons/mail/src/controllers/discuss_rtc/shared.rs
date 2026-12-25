//! Shared plumbing of the discuss rtc controllers unit: the `Value`-boundary
//! helpers the dynamic calls need (recordsets returned by a model method
//! cross as ids — ORM contract §14), the route builders (`endpoint_of` /
//! `make_route` / `make_mail_route` — the `route` decorator plus the
//! `add_guest_to_context` wrapper of `mail_route`), the Python scalar browse
//! (`browse(0)` is the empty recordset) and the werkzeug descriptions of the
//! HTTP exceptions the handlers raise.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;
use odoo_http::routing_map::{Handler, Route, RouteArgs, RoutingOpts};

use crate::tools::discuss::{routes, Store, StoreHandle};

/// The default description of a werkzeug `BadRequest` (HTTP 400):
/// `raise BadRequest()` with no message. The port has no error variant
/// mapping to 400 (see the status file); the description is kept.
pub const BAD_REQUEST: &str = "400 Bad Request: The browser (or proxy) sent a request that this server could not understand.";

/// `raise BadRequest()`.
pub fn bad_request() -> OdooError {
    OdooError::internal(BAD_REQUEST)
}

/// `int(value)` on a decimal string (`ValueError` → internal error, like the
/// Python `int()` in a handler).
pub fn py_int(value: &Value) -> OdooResult<i64> {
    value.to_i64().ok_or_else(|| {
        OdooError::internal(format!("invalid literal for int() with base 10: {}", value.py_repr()))
    })
}

/// What a dynamic call returned (`Ret` → `Value`), for the calls whose result
/// is used as a value (`Ret::None` reads as the falsy `False`).
pub fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(recs) => rec_ids_value(&recs)
            .map_err(|err| OdooError::internal(format!("{what}: {err}"))),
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
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(format!(
                    "cannot pass a not-yet-saved recordset of {} through a dynamic call",
                    recs.model_name(),
                )))
            }
        }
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

/// `model.browse(id)` on a scalar id: Python's `browse` maps a falsy id (`0`,
/// `False`) onto the empty recordset (`if not ids: ids = ()`), while the
/// port's `Records::browse` panics on the falsy real id `0` (the list-shape
/// assert). The scalar form is what the controllers call.
pub fn browse_scalar(env: &Environment, model: &str, id: i64) -> Records {
    if id == 0 {
        env.model(model)
    } else {
        env.model(model).browse(id)
    }
}

/// `Store()` — the store the controllers feed (`Store.__init__` with no bus
/// channel).
pub fn new_store() -> Pin<Box<dyn Future<Output = OdooResult<StoreHandle>> + Send>> {
    Box::pin(Store::new(None, None, None, None))
}

/// `store.as_dict()` — the JSON shape the jsonrpc responses carry. The
/// tools' `as_dict` holds a `MutexGuard` across an await
/// (tools/discuss/store.rs:914-918), so its future is not `Send` and cannot
/// cross the handler's `Send` future: drive it on the current thread (the
/// documented `block_on` seam, docs/ORM_DESIGN.md §11).
/// INTEGRATION: call `store.as_dict()` directly once the tools unit keeps the
/// guard out of the await.
pub fn store_as_dict(store: &StoreHandle) -> OdooResult<Value> {
    odoo_orm::registry::block_on(store.as_dict())
}

/// The endpoint of one `@route` method, as a [`Handler`]: the plain wrapper
/// the `http_route!` macro builds around an `async fn(req, args)` body.
pub fn endpoint_of(
    body: for<'a> fn(&'a Request, RouteArgs) -> Pin<Box<dyn Future<Output = OdooResult<odoo_http::response::Response>> + Send + 'a>>,
) -> Handler {
    Arc::new(body)
}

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

/// The `mail_route` decorator (`tools/discuss.py:116`): the [`make_route`]
/// stack with every built route wrapped by `add_guest_to_context` — the
/// Python `@route(...) @add_guest_to_context`.
pub fn make_mail_route(
    paths: &'static [&'static str],
    routing: RoutingOpts,
    accepted: Option<&'static [&'static str]>,
    fname: &'static str,
    endpoint: Handler,
) -> Vec<Route> {
    make_route(paths, routing, accepted, fname, endpoint)
        .into_iter()
        .map(routes::mail_route)
        .collect()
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
        assert_eq!(py_int(&v!(3.9)).unwrap(), 3);
        assert!(py_int(&v!("abc")).is_err());
        assert!(py_int(&Value::Null).is_err());
    }

    /// `ret_to_recs`: recordsets pass through, ids are browsed, falsy values
    /// give the empty recordset.
    #[test]
    fn test_ret_to_recs() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_rtc_shared", Vec::new());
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
        assert_eq!(ret_to_recs(Ret::Value(v!(false)), &env, "mail.guest").unwrap(), empty);
    }

    /// `browse_scalar`: the scalar `browse` of the controllers — `0` is the
    /// empty recordset (`if not ids: ids = ()` in Python).
    #[test]
    fn test_browse_scalar() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_rtc_browse", Vec::new());
        let class = odoo_orm::model_class::ModelClass::new(
            "discuss.channel",
            odoo_orm::model_class::ModelMeta::new("discuss.channel"),
        );
        registry.set_model("discuss.channel", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        assert!(browse_scalar(&env, "discuss.channel", 0).is_empty());
        assert_eq!(browse_scalar(&env, "discuss.channel", 4).ids(), &[Id::Db(4)]);
    }

    /// `recs_eq` and `rec_ids_value`: recordset equality is model + ids as a
    /// set; a recordset crosses as its id list, an empty one as `False`.
    #[test]
    fn test_recs_eq_and_rec_ids_value() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_rtc_eq", Vec::new());
        let class = odoo_orm::model_class::ModelClass::new(
            "mail.guest",
            odoo_orm::model_class::ModelMeta::new("mail.guest"),
        );
        registry.set_model("mail.guest", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let a = env.model("mail.guest").browse(7);
        let b = env.model("mail.guest").browse(9);
        assert!(recs_eq(&a, &a));
        assert!(!recs_eq(&a, &b));
        assert_eq!(rec_ids_value(&env.model("mail.guest").browse(())).unwrap(), v!(false));
        assert_eq!(rec_ids_value(&a).unwrap(), v!([7]));
        assert_eq!(rec_ids_value(&a.concat_one(&b).unwrap()).unwrap(), v!([7, 9]));
    }

    /// `ret_value`: the shapes a dynamic call may return.
    #[test]
    fn test_ret_value() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_rtc_ret", Vec::new());
        let class = odoo_orm::model_class::ModelClass::new(
            "mail.guest",
            odoo_orm::model_class::ModelMeta::new("mail.guest"),
        );
        registry.set_model("mail.guest", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        assert_eq!(ret_value(Ret::None, "x").unwrap(), v!(false));
        assert_eq!(ret_value(Ret::Value(v!(3)), "x").unwrap(), v!(3));
        // a recordset crosses as its id list
        assert_eq!(
            ret_value(Ret::Records(env.model("mail.guest").browse(5)), "x").unwrap(),
            v!([5])
        );
    }
}
