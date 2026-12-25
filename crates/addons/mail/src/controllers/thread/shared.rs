//! Helpers shared by the modules of the mail thread controller unit: the
//! dynamic-call plumbing (`Ret` conversions, the recordset/value crossings of
//! contract §14), the parameter filters of the route decorators
//! (`filter_kwargs`), the route builders (`endpoint_of` / `make_mail_route`,
//! the `route` decorator plus the `add_guest_to_context` wrapper of
//! `mail_route`), and the small port shims of the Python constructs the
//! controllers read (`int()`, the `ir.config_parameter` lookups, the current
//! persona, the model class chain of `isinstance`).

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Handler, Route, RouteArgs, RoutingOpts};

use crate::tools::discuss::routes;
use crate::tools::discuss::{AttrValue, FieldItem, FieldList, Relation, RelationKind, Store, StoreHandle};
use crate::tools::discuss::fields::{Fields, RelationParams, RelationTarget};
use crate::tools::discuss::store::StoreShared;

/// `("field", "operator", value)`: one legacy domain leaf, as the `Value` a
/// domain list carries (the `v!` literal form converts every element through
/// `Value::from`, which a `Value` element does not implement, so the dynamic
/// leaves go through this helper — the mail_message_2 convention).
pub fn leaf(field: &str, operator: &str, value: impl Into<Value>) -> Value {
    Value::from_vec([Value::from(field), Value::from(operator), value.into()])
}

/// `[leaf, leaf, ...]`: a whole legacy domain whose leaves carry dynamic
/// values (`v!([leaf(...)])` has the same `Value`-element restriction).
pub fn domain(leaves: impl IntoIterator<Item = Value>) -> Value {
    Value::from_vec(leaves)
}

/// `request.env.context[key]` — the Python dict subscript (a `KeyError` on a
/// missing key, as an internal error; the recordsets of the context cross as
/// ids, contract §14).
pub fn context_value(env: &Environment, key: &str) -> OdooResult<Value> {
    env.context()
        .get(key)
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?} (request.env.context)")))
}

/// `int(value)` on a decimal string (`ValueError` → internal error, like the
/// Python `int()` in a handler).
pub fn py_int(value: &Value) -> OdooResult<i64> {
    value
        .to_i64()
        .ok_or_else(|| OdooError::internal(format!("invalid literal for int() with base 10: {}", value.py_repr())))
}

/// What a dynamic call returned (`Ret` → `Value`), for the calls whose result
/// is used as a value.
pub fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(recs) => rec_ids_value(&recs)
            .map_err(|err| OdooError::internal(format!("{what}: {err}"))),
    }
}

/// What a dynamic call returned as a dict (`Ret` → `Object`).
pub fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(Value::Object(object)) => Ok(object),
        Ret::Value(other) => Err(OdooError::internal(format!(
            "{what} did not return a dict, got {}",
            other.type_name()
        ))),
        Ret::None => Err(OdooError::internal(format!("{what} returned None, expected a dict"))),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} returned a recordset, expected a dict"))),
    }
}

/// The recordset a dynamic call stands for (a `Ret::Records`, a record id /
/// list of ids read back on `model`, or a falsy value → the empty recordset —
/// the `ret_to_recs` shape of `tools/discuss/shared.rs`).
pub fn ret_records(ret: Ret, env: &Environment, model: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::Value(ref value) if !value.is_truthy() => Ok(env.model(model)),
        Ret::Value(ref value) => Ok(env.model(model).browse(ids_of(value))),
        Ret::None => Ok(env.model(model)),
    }
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value), as `browse` input.
pub fn ids_of(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The record ids a recordset stands for in a dynamic call or a context value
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

/// The `str()` of a record id — the JSON object key a dict keyed by records
/// carries (`thread._mail_get_partners()[thread.id]`).
pub fn record_dict_key(id: &Id) -> String {
    id.to_value().to_string()
}

/// `**{key: value for key, value in kwargs.items() if key in allowed}` —
/// keep only the keys the model method accepts (the strong-parameter filter).
pub fn filter_kwargs(kwargs: &Object, allowed: &Value) -> Object {
    let mut filtered = Object::new();
    for (key, value) in kwargs {
        let matches = match allowed.as_slice() {
            Some(names) => names.iter().any(|name| name.as_str() == Some(key.as_str())),
            None => allowed.as_str() == Some(key.as_str()),
        };
        if matches {
            filtered.insert(key.clone(), value.clone());
        }
    }
    filtered
}

/// The route parameters minus the names the endpoint binds itself (the
/// Python `**kwargs` of a handler signature).
pub fn without_keys(kwargs: &Object, keys: &[&str]) -> Object {
    let mut rest = Object::new();
    for (key, value) in kwargs {
        if !keys.contains(&key.as_str()) {
            rest.insert(key.clone(), value.clone());
        }
    }
    rest
}

/// `ir.config_parameter.get_str(key)` on the sudo model — the hardcoded-key
/// lookups the controllers make.
pub async fn config_param_str(env: &Environment, key: &str) -> OdooResult<String> {
    let value = ret_value(
        env.model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[v!(key)], &Object::new())
            .await?,
        "ir.config_parameter.get_str",
    )?;
    Ok(value.as_str().unwrap_or_default().to_string())
}

/// `ir.config_parameter.get_bool(key)` on the sudo model.
pub async fn config_param_bool(env: &Environment, key: &str) -> OdooResult<bool> {
    Ok(ret_value(
        env.model("ir.config_parameter")
            .sudo(true)
            .call("get_bool", &[v!(key)], &Object::new())
            .await?,
        "ir.config_parameter.get_bool",
    )?
    .is_truthy())
}

/// `request.env["res.users"]._get_current_persona()` — the `(user, guest)`
/// pair, read back as recordsets.
pub async fn current_persona(env: &Environment) -> OdooResult<(Records, Records)> {
    let persona = ret_value(
        env.model("res.users").call("_get_current_persona", &[], &Object::new()).await?,
        "res.users._get_current_persona",
    )?;
    let mut parts = persona.as_slice().unwrap_or_default().iter();
    let user = parts.next().map(|ids| env.model("res.users").browse(ids_of(ids))).unwrap_or_else(|| env.model("res.users"));
    let guest = parts.next().map(|ids| env.model("mail.guest").browse(ids_of(ids))).unwrap_or_else(|| env.model("mail.guest"));
    Ok((user, guest))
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
    body: for<'a> fn(&'a Request, RouteArgs) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>>,
) -> Handler {
    Arc::new(body)
}

/// The `route` decorator with its `route_wrapper`, by hand: the kwargs filter
/// of the wrapper is inlined here (the `accepted` parameter list of the
/// Python method; `None` for a method taking a `**kw` — everything is kept —
/// and `Some(&[])` for a method taking no parameter at all), and the `Route`s
/// are built with the shim's [`RoutingOpts`] / [`Route`] machinery.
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

/// [`make_route`] plus the [`routes::mail_route`] wrapper — the Python
/// `@route(...) @add_guest_to_context` stack of `mail_route`.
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

/// `res.one(field_name, fields, value=<recordset>)` on a field list: the
/// Python passes the recordset as the `value` of the relation, and
/// `Relation._get_value` turns it into the relation records
/// (`_copy_with_records`), keeping the data key `field_name`. The port's
/// [`FieldList::one`] cannot express a field name *and* records at once (the
/// [`RelationTarget`] is an enum), so the relation is built on the records
/// directly and carried by an `Attr` under the data key.
pub async fn one_with_value(
    shared: &Arc<StoreShared>,
    field_list: &Arc<FieldList>,
    field_name: &str,
    records: &Records,
    fields: Fields,
    params: &RelationParams,
) -> OdooResult<()> {
    let relation = Relation::new(
        shared,
        RelationKind::One,
        RelationTarget::Records(records.clone()),
        fields,
        params,
    )
    .await?;
    field_list
        .attr(field_name, AttrValue::Relation(Box::new(relation)), None, false, false)
        .await
}

/// `res.many(field_name, fields, value=<recordset>)` — the `Many` shape of
/// [`one_with_value`].
pub async fn many_with_value(
    shared: &Arc<StoreShared>,
    field_list: &Arc<FieldList>,
    field_name: &str,
    records: &Records,
    fields: Fields,
    params: &RelationParams,
) -> OdooResult<()> {
    let relation = Relation::new(
        shared,
        RelationKind::Many,
        RelationTarget::Records(records.clone()),
        fields,
        params,
    )
    .await?;
    field_list
        .attr(field_name, AttrValue::Relation(Box::new(relation)), None, false, false)
        .await
}

/// `res.many(field_name, fields, value=<ids>)` — a `Many` relation whose
/// value is a plain list of ids (the value is written as is by
/// `Many._get_id`).
pub async fn many_with_ids_value(
    field_list: &Arc<FieldList>,
    field_name: &str,
    ids: Value,
    params: &RelationParams,
) -> OdooResult<()> {
    field_list
        .many(
            RelationTarget::FieldName(field_name.to_string()),
            Fields::List(Vec::<FieldItem>::new()),
            RelationParams {
                value: AttrValue::Static(ids),
                ..params.clone()
            },
        )
        .await
}

/// `isinstance(records, request.env.registry[base_name])` (webclient.py:31):
/// whether the model inherits (transitively) from `base_name` — the closure
/// of the `_inherit` / `_inherits` chains of the model's definitions, i.e.
/// Python's `_base_classes__` (`registry.models_meta`).
pub fn class_inherits_model(env: &Environment, model_name: &str, base_name: &str) -> bool {
    if model_name == base_name {
        return true;
    }
    let mut queue: Vec<String> = vec![model_name.to_string()];
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(name) = queue.pop() {
        if name == base_name {
            return true;
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        // the `_inherits` delegation also puts the comodel in the bases
        if let Some(class) = env.registry().get(&name) {
            for comodel in class.inherits().keys() {
                if comodel == base_name {
                    return true;
                }
                queue.push(comodel.clone());
            }
        }
        let defs: Vec<odoo_orm::model_class::ModelMeta> = {
            let metas = env.registry().models_meta();
            match metas.get(&name) {
                Some(composition) => composition.defs.iter().map(|def| def.meta()).collect(),
                None => continue,
            }
        };
        for meta in defs {
            if meta.name.as_deref() == Some(base_name) {
                return true;
            }
            queue.extend(meta.inherit.iter().cloned());
        }
    }
    false
}
