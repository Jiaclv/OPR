//! Port of `odoo/service/model.py` (unit: service-rpc).
//!
//! The "object" RPC service: `call_kw`, `dispatch` (`execute` / `execute_kw`),
//! `execute_cr` and `_traverse_containers`. The file also owns the per-request
//! RPC information Python keeps as attributes of `threading.current_thread()`
//! (`uid`, `dbname`, `rpc_model_method`, `url` — set in model.py:79,
//! model.py:104, common.py:21-26, requestlib.py:427, router.py:148-149), and
//! the [`ModelRpcServices`] hook of docs/HTTP_DESIGN.md §6.

use std::cell::RefCell;
use std::future::Future;
use std::sync::Arc;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Ret};
use odoo_orm::records::{ContextReplace, Records};
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_tools::api_key::is_readonly_api_key;
use odoo_tools::safe_eval::_UNSAFE_ATTRIBUTES;

use crate::common;

//
// The thread attributes of the Python server (`threading.current_thread()`).
//

/// The per-request RPC information Python keeps as attributes of
/// `threading.current_thread()`. The port keeps it in a task-local (Rust has
/// no thread-bound request); it is inherited by the whole async task handling
/// the request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RpcInfo {
    /// `threading.current_thread().uid` (model.py:79, router.py:148).
    pub uid: Option<i64>,
    /// `threading.current_thread().dbname` (router.py:149, ir_cron.py:193).
    pub dbname: Option<String>,
    /// `threading.current_thread().rpc_model_method` (model.py:104,
    /// web/controllers/dataset.py:31).
    pub rpc_model_method: Option<String>,
    /// `threading.current_thread().url` (requestlib.py:427, router.py:274),
    /// read by `exp_authenticate` (common.py:24).
    pub url: Option<String>,
}

tokio::task_local! {
    static RPC_INFO: RefCell<RpcInfo>;
}

/// Run ``body`` as the door of an RPC request, with a fresh RPC info whose
/// ``uid`` and ``dbname`` are given (Python: router.py:148-149 sets
/// `threading.current_thread().uid = None; .dbname = None` at the door of
/// `dispatch_rpc`).
pub async fn with_rpc_info<F, R>(uid: Option<i64>, dbname: Option<String>, body: F) -> R
where
    F: Future<Output = R>,
{
    let info = RefCell::new(RpcInfo { uid, dbname, rpc_model_method: None, url: None });
    RPC_INFO.scope(info, body).await
}

/// A snapshot of the current RPC info — Python reading the attributes of
/// `threading.current_thread()`. A field is `None` when the attribute was
/// never set on the thread, and the whole info is the default one outside
/// [`with_rpc_info`] (Python's `getattr(thread, 'x', None)`).
pub fn rpc_info() -> RpcInfo {
    RPC_INFO.try_with(|info| info.borrow().clone()).unwrap_or_default()
}

/// Mutate the current RPC info in place — Python's
/// `threading.current_thread().x = y`. Returns `false` (and does nothing)
/// outside [`with_rpc_info`].
pub fn update_rpc_info(f: impl FnOnce(&mut RpcInfo)) -> bool {
    RPC_INFO.try_with(|info| f(&mut info.borrow_mut())).is_ok()
}

/// `Params` (model.py:20): representation of the parameters of a call, that
/// can be stringified for display/logging. Python stores references
/// (`self.args = args`); the port borrows for the same reason.
pub struct Params<'a> {
    /// The positional arguments (`self.args`).
    pub args: &'a [Value],
    /// The keyword arguments (`self.kwargs`).
    pub kwargs: &'a Object,
}

impl<'a> Params<'a> {
    /// `Params(args, kwargs)`.
    pub fn new(args: &'a [Value], kwargs: &'a Object) -> Params<'a> {
        Params { args, kwargs }
    }
}

impl std::fmt::Display for Params<'_> {
    /// `__str__`: `repr(arg)` for each positional argument, then
    /// `key=value!r` for the keyword arguments in sorted key order, joined
    /// with `', '`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut params: Vec<String> = self.args.iter().map(Value::py_repr).collect();
        let mut kwargs: Vec<(&String, &Value)> = self.kwargs.iter().collect();
        // Python: `sorted(self.kwargs.items())` — unique keys, so sort by key
        kwargs.sort_by(|a, b| a.0.cmp(b.0));
        params.extend(kwargs.iter().map(|(key, value)| format!("{key}={}", value.py_repr())));
        write!(f, "{}", params.join(", "))
    }
}

/// `get_public_method(model, name)` (orm/models.py:199): get the public
/// method ``name`` of the model, raising when it does not exist or is not
/// accessible. Accessible methods are public (not prefixed with `_`), not one
/// of `_UNSAFE_ATTRIBUTES` and not decorated with `@api.private`.
///
/// The canonical port belongs to `models_access` (unit orm-access); this is
/// the check the RPC layer makes with the registry alone (the classmethod /
/// staticmethod detection of the Python function has no equivalent in the
/// Rust calling convention — see the status file).
pub fn get_public_method(model: &Records, name: &str) -> OdooResult<Arc<Method>> {
    let e = format!(
        "Private methods (such as '{}.{}') cannot be called remotely.",
        model.model_name(),
        name,
    );
    // Python: `if name.startswith('_') or name in _UNSAFE_ATTRIBUTES: raise AccessError(e)`
    if name.starts_with('_') || _UNSAFE_ATTRIBUTES.contains(&name) {
        return Err(OdooError::access(e));
    }
    // Python: `method = getattr(cls, name, None)`; `if not callable(method)`.
    let chain = match model.class().method_chain(name) {
        Some(chain) => chain,
        None => {
            // Python: `raise AttributeError(f"The method '{model._name}.{name}' does not exist")`
            return Err(OdooError::internal(format!(
                "The method '{}.{}' does not exist",
                model.model_name(),
                name,
            )));
        }
    };
    // Python: `if method == getattr(model, name, None)` — classmethods and
    // staticmethods cannot be called remotely; Dropped (no equivalent).
    // Python: walk the MRO and refuse any `_api_private` implementation.
    for method in chain.0.iter() {
        if method.flags.private_ {
            return Err(OdooError::access(e));
        }
    }
    chain.get(0).map_or_else(
        || Err(OdooError::internal("empty method chain")),
        |method| Ok(Arc::clone(method)),
    )
}

/// `call_kw(model, name, args, kwargs)` (model.py:32): invoke the given
/// method ``name`` on the recordset ``model``.
///
/// Private methods cannot be called, only ones returned by
/// [`get_public_method`].
pub async fn call_kw(model: &Records, name: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    // Python: `method = get_public_method(model, name)`
    let method = get_public_method(model, name)?;

    // get the records and context
    let (recs, args) = if method.flags.model {
        // @api.model -> no ids
        (model.clone(), args.to_vec())
    } else {
        // Python: `ids, args = args[0], args[1:]`
        let (ids, rest) = match args.split_first() {
            Some((ids, rest)) => (ids, rest),
            None => return Err(OdooError::internal("list index out of range")),
        };
        // Python: `recs = model.browse(ids)`
        (model.browse(browse_ids(ids)?), rest.to_vec())
    };

    // altering kwargs is a cause of errors, for instance when retrying a
    // request after a serialization error: the retry is done without context!
    let (kwargs, context) = split_context(kwargs, recs.env().context())?;
    // Python: `recs = recs.with_context(context)` — a positional dict replaces
    // the whole context (orm/models.py:5508).
    let recs = recs.with_context(ContextReplace(context));

    // call
    log::debug!("call {}.{}({})", recs, name, Params::new(&args, &kwargs));
    let result = recs.call(name, &args, &kwargs).await?;

    // adapt the result
    if name == "create" {
        // special case for method 'create':
        // Python: `result.id if isinstance(args[0], Mapping) else result.ids`
        let first = match args.first() {
            Some(first) => first,
            None => return Err(OdooError::internal("list index out of range")),
        };
        let created = match result {
            Ret::Records(created) => created,
            Ret::Value(value) => {
                return Err(OdooError::internal(format!(
                    "'{}' object has no attribute 'id'",
                    value.type_name(),
                )));
            }
            Ret::None => {
                return Err(OdooError::internal("'NoneType' object has no attribute 'id'"));
            }
        };
        if first.as_object().is_some() {
            Ok(created.id()?.to_value())
        } else {
            Ok(Value::from(created.ids().iter().map(Id::to_value).collect::<Vec<_>>()))
        }
    } else {
        match result {
            // Python: `elif isinstance(result, BaseModel): result = result.ids`
            Ret::Records(recs) => Ok(Value::from(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())),
            Ret::Value(value) => Ok(value),
            Ret::None => Ok(null),
        }
    }
}

/// The ids argument of `call_kw` (model.py:44): Python passes it straight to
/// `model.browse(ids)`, which accepts a single id or a sequence of ids; the
/// port converts the dynamic value the same way.
fn browse_ids(ids: &Value) -> OdooResult<Vec<Id>> {
    match ids.as_slice() {
        Some(items) => items.iter().map(Id::from_value).collect(),
        None => Ok(vec![Id::from_value(ids)?]),
    }
}

/// The kwargs/context handling of `call_kw` (model.py:47-55), extracted as a
/// function to be testable on its own: the keyword arguments without their
/// `context` entry, and the context to call the method with. Python:
/// `kwargs.pop('context', None) or {}`, completed with the `website_id` /
/// `host_id` of the environment context when they are absent
/// ("TODO: remove this crap O.o" says the source).
fn split_context(kwargs: &Object, env_context: &Object) -> OdooResult<(Object, Object)> {
    let mut kwargs = kwargs.clone();
    let mut context = match kwargs.shift_remove("context") {
        // Python: `context = kwargs.pop('context', None) or {}`
        Some(value) if value.is_truthy() => match value {
            Value::Object(object) => object,
            other => {
                // Python: `dict(context)` in with_context would raise
                // TypeError on a non-mapping.
                return Err(OdooError::internal(format!(
                    "argument of type '{}' is not iterable",
                    other.type_name(),
                )));
            }
        },
        _ => Object::new(),
    };
    if !context.contains_key("website_id") {
        if let Some(website_id) = env_context.get("website_id").filter(|value| value.is_truthy()) {
            context.insert("website_id".to_string(), website_id.clone());
        }
    }
    if !context.contains_key("host_id") {
        if let Some(host_id) = env_context.get("host_id").filter(|value| value.is_truthy()) {
            context.insert("host_id".to_string(), host_id.clone());
        }
    }
    Ok((kwargs, context))
}

/// The `execute` / `execute_kw` argument splitting of `dispatch`
/// (model.py:80-90), extracted as a function to be testable on its own: the
/// positional arguments of the model method and its keyword arguments.
fn split_method_params(method: &str, args: Vec<Value>) -> OdooResult<(Vec<Value>, Object)> {
    match method {
        "execute" => Ok((args, Object::new())),
        "execute_kw" => {
            // accept: (args, kw=None)
            let mut args = args;
            if args.len() == 1 {
                args.push(v!({}));
            }
            // Python: `args, kw = args`
            match args.len() {
                0 => Err(OdooError::internal("not enough values to unpack (expected 2, got 0)")),
                2 => {
                    let kw = args.pop().expect("two arguments");
                    let kw = match kw {
                        Value::Null => Object::new(),
                        value => Object::from_value(&value)?,
                    };
                    Ok((args, kw))
                }
                n => Err(OdooError::internal(format!("too many values to unpack (expected 2, got {n})"))),
            }
        }
        // Python: `raise NameError(f"Method not available {method}")`
        _ => Err(OdooError::internal(format!("Method not available {method}"))),
    }
}

/// `dispatch(method, params)` (model.py:72): dispatch an "object" service
/// call — `(db, uid, passwd, model, method, *args)`, plus a final `kwargs`
/// dict for `execute_kw`.
pub async fn dispatch(method: &str, params: &[Value]) -> OdooResult<Value> {
    // Python: `db, uid, passwd, model, method_, *args = params`
    if params.len() < 5 {
        return Err(OdooError::internal(format!(
            "not enough values to unpack (expected at least 5, got {})",
            params.len(),
        )));
    }
    let db: String = String::from_value(&params[0])?;
    // Python: `uid = int(uid)`
    let uid = params[1].to_i64().ok_or_else(|| {
        OdooError::internal(format!("invalid literal for int() with base 10: {}", params[1].py_repr()))
    })?;
    let passwd = &params[2];
    let model: String = String::from_value(&params[3])?;
    let method_: String = String::from_value(&params[4])?;
    let args: Vec<Value> = params[5..].to_vec();

    if !passwd.is_truthy() {
        // Python: `raise AccessDenied`
        return Err(OdooError::access_denied());
    }
    // Python: `threading.current_thread().uid = uid`
    update_rpc_info(|info| info.uid = Some(uid));
    let (args, kw) = split_method_params(method, args)?;

    let readonly = is_readonly_api_key(passwd.as_str().ok_or_else(|| {
        OdooError::internal(format!("expected str, got {}", passwd.py_repr()))
    })?);
    // access checked once we open a cursor
    let registry = Registry::get_or_new(&db)?;
    registry
        .cursor(readonly)
        .await?
        .autoclose(|cr| async move {
            // Python: `api.Environment(cr, api.SUPERUSER_ID, {})['res.users']
            //          ._check_uid_passwd(uid, passwd)`
            let env = Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), false, Arc::clone(&registry))?;
            env.model("res.users")
                .call("_check_uid_passwd", &[Value::from(uid), passwd.clone()], &Object::new())
                .await?;
            // Python: `return execute_cr(cr, uid, model, method_, args, kw)`
            execute_cr(&cr, uid, &model, &method_, &args, &kw).await
        })
        .await
}

/// `execute_cr(cr, uid, obj, method, args, kw)` (model.py:96): call the method
/// ``method`` on the recordset of ``obj``, in the environment of ``uid``.
///
/// Python wraps the call in `retrying` (`odoo.http.retrying`, unit
/// http-dispatch): the wrapped call is [`execute_cr_call`] and the steps after
/// it are [`execute_cr_after`]. The body cannot run until the retrying
/// wrapper is integrated — see the `todo!` below.
pub async fn execute_cr(cr: &Cursor, uid: i64, obj: &str, method: &str, args: &[Value], kw: &Object) -> OdooResult<Value> {
    let registry = Registry::get_or_new(cr.dbname())?;
    // Python: `env = api.Environment(cr, uid, {})`
    let env = Environment::new(cr.clone(), uid, Object::new(), false, registry)?;
    // Python: `env.transaction.default_env = env` (ensure this is the default
    // env for the call) — the orm-core snapshot has no setter for it yet.
    // Python: `recs = env.get(obj)`
    let recs = match env.try_model(obj) {
        Ok(recs) => recs,
        // Python: `raise UserError(f"Object {obj} doesn't exist")`
        Err(_) => return Err(OdooError::user(format!("Object {obj} doesn't exist"))),
    };
    // Python: `threading.current_thread().rpc_model_method = f'{obj}.{method}'`
    update_rpc_info(|info| info.rpc_model_method = Some(format!("{obj}.{method}")));
    // `recs` / `args` / `kw` are what the integrator's `retrying`-wrapped call
    // consumes (see the todo below)
    let _ = (recs, args, kw);
    todo!(
        "TODO(port): service/model.py:105 uses odoo.http.retrying.retrying(partial(call_kw, recs, method, args, kw), env) (unit http-dispatch) — \
         call execute_cr_call(&recs, method, args, kw).await then execute_cr_after(result, method, obj); \
         also service/model.py:100 `env.transaction.default_env = env` needs a Transaction setter (unit orm-core)"
    )
}

/// The `partial(call_kw, recs, method, args, kw)` of model.py:105, written in
/// full so the integrator can wrap it in `retrying(..., env)`.
pub async fn execute_cr_call(recs: &Records, method: &str, args: &[Value], kw: &Object) -> OdooResult<Value> {
    call_kw(recs, method, args, kw).await
}

/// The tail of `execute_cr` after the `retrying` wrapper (model.py:107-112):
/// warn when the method returned `None`, and return the result.
pub fn execute_cr_after(result: Value, method: &str, obj: &str) -> OdooResult<Value> {
    // Python: `for x in _traverse_containers(result, lazy): x._value` — force
    // the evaluation of the `lazy` values before the cursor closes. A `Value`
    // is always evaluated (`odoo.tools.lazy` is Dropped), so the forcing loop
    // has no equivalent; see the status file.
    if result.is_null() {
        // Python: `_logger.info('The method %s of the object %s cannot return `None`!', method, obj)`
        log::info!("The method {method} of the object {obj} cannot return `None`!");
    }
    Ok(result)
}

/// `_traverse_containers(val, type_)` (model.py:115): the atoms selected by
/// ``type_`` (a predicate standing for the Python type or type tuple),
/// traversing through standard containers (non-string mappings or sequences)
/// *unless* they are selected by the filter. Python yields lazily; the port
/// collects the atoms in a `Vec` (the only use iterates the whole result).
pub fn _traverse_containers(val: &Value, type_: fn(&Value) -> bool) -> Vec<Value> {
    let mut atoms = Vec::new();
    _traverse_containers_into(val, type_, &mut atoms);
    atoms
}

/// The body of [`_traverse_containers`], collecting into ``atoms``.
fn _traverse_containers_into(val: &Value, type_: fn(&Value) -> bool, atoms: &mut Vec<Value>) {
    if type_(val) {
        // Python: `if isinstance(val, type_): yield val` — a selected value is
        // yielded whole, container or not.
        atoms.push(val.clone());
    } else if val.as_str().is_some() || matches!(val, Value::Binary(_)) {
        // Python: `elif isinstance(val, (str, bytes, BaseModel)): return` —
        // strings and bytes are leaves. (A recordset never appears here:
        // `call_kw` adapts it to ids before the result is traversed.)
    } else if let Some(mapping) = val.as_object() {
        // Python: `elif isinstance(val, Mapping)` — traverse the keys and values
        for (key, value) in mapping {
            let key = Value::from(key.as_str());
            if type_(&key) {
                atoms.push(key);
            }
            _traverse_containers_into(value, type_, atoms);
        }
    } else if let Some(sequence) = val.as_slice() {
        // Python: `elif isinstance(val, Sequence)`
        for value in sequence {
            _traverse_containers_into(value, type_, atoms);
        }
    }
}

/// The implementation of the `odoo_http::router::RpcServices` hook
/// (docs/HTTP_DESIGN.md §6) as plain methods: the trait itself lives in
/// odoo-http (unit http-routing), a crate *above* this one. The integrator
/// writes `impl odoo_http::router::RpcServices for ModelRpcServices`,
/// delegating to [`ModelRpcServices::call`].
pub struct ModelRpcServices;

impl ModelRpcServices {
    /// `dispatch_rpc(service_name, method, params)` (http/router.py:128):
    /// dispatch an RPC call to the `object` / `common` / `db` service, with
    /// the thread uid/dbname reset at the door.
    pub async fn call(&self, service: &str, method: &str, args: &[Value]) -> OdooResult<Value> {
        // Python: `threading.current_thread().uid = None; .dbname = None`
        // (router.py:148-149). Mutate the ambient info when there is one,
        // else open a fresh scope — Python sets the attributes on the thread
        // object either way.
        let body = self.dispatch_service(service, method, args);
        if update_rpc_info(|info| {
            info.uid = None;
            info.dbname = None;
        }) {
            body.await
        } else {
            with_rpc_info(None, None, body).await
        }
    }

    /// The service → module dispatch (router.py:138-143): Python's
    /// `service_name` is `'object'` for `odoo.service.model`; the module name
    /// `model` is accepted as an alias.
    async fn dispatch_service(&self, service: &str, method: &str, args: &[Value]) -> OdooResult<Value> {
        match service {
            "object" | "model" => dispatch(method, args).await,
            "common" => common::dispatch(method, args).await,
            "db" => {
                todo!("TODO(port): odoo/service/__init__.py: uses odoo.service.db (not ported: database RPC wrappers)")
            }
            _ => Err(OdooError::internal(format!("Invalid service name: {service}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::method::{BoxedMethod, MethodCtx};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};

    /// `Result::unwrap_err` for a result whose Ok type has no `Debug`.
    fn unwrap_err<T>(result: OdooResult<T>) -> OdooError {
        match result {
            Ok(_) => panic!("expected an error"),
            Err(err) => err,
        }
    }

    /// A method body for the test chains: it never runs — the unit-shim
    /// `Records::call` is a `todo!` of unit orm-records.
    fn dummy<'a>(
        _recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async { Ok(Ret::None) })
    }

    /// A res.partner class with the methods the tests call through
    /// `call_kw` / `get_public_method`.
    fn test_class_with_methods() -> Arc<ModelClass> {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.methods.insert(
            "public_plain".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("public_plain", dummy)])),
        );
        class.methods.insert(
            "public_model".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("public_model", dummy).model()])),
        );
        class.methods.insert(
            "public_create".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("public_create", dummy).create_multi()])),
        );
        class.methods.insert(
            "_private".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_private", dummy)])),
        );
        // a chain whose base implementation is private, like an `@api.private`
        // method reached through the MRO
        class.methods.insert(
            "mixed".to_string(),
            Arc::new(MethodChain::from_methods(vec![
                Method::new("mixed", dummy),
                Method::new("mixed", dummy).private(),
            ])),
        );
        Arc::new(class)
    }

    /// A detached environment (no cursor, no database) over a registry with
    /// the test class, and a two-record res.partner recordset.
    fn test_recs() -> (Environment, Records) {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.models.insert("res.partner".into(), test_class_with_methods());
        let env = Environment::detached(Arc::new(registry));
        let recs = env.model("res.partner").browse(vec![1_i64, 2]);
        (env, recs)
    }

    #[test]
    fn test_params_display() {
        let args = [v!(1), v!("x")];
        let kwargs = vals! {"b": 2, "a": v!([1])};
        let params = Params::new(&args, &kwargs);
        assert_eq!(params.to_string(), "1, 'x', a=[1], b=2");
        // empty parameters render as the empty string
        assert_eq!(Params::new(&[], &Object::new()).to_string(), "");
    }

    #[test]
    fn test_traverse_containers() {
        let int_atom = |value: &Value| value.as_i64().is_some();
        let str_atom = |value: &Value| value.as_str().is_some();
        let object_atom = |value: &Value| value.as_object().is_some();

        // an int filter traverses lists, tuples and dicts (values only)
        let val = v!([1, "s", v!([2]), v!({"k": 3})]);
        assert_eq!(
            _traverse_containers(&val, int_atom),
            vec![v!(1), v!(2), v!(3)],
        );
        // a str filter yields the string values and the mapping keys
        assert_eq!(_traverse_containers(&val, str_atom), vec![v!("s"), v!("k")]);
        // a scalar selected by the filter is yielded
        assert_eq!(_traverse_containers(&v!(7), int_atom), vec![v!(7)]);
        // a scalar not selected yields nothing
        assert!(_traverse_containers(&v!(7), str_atom).is_empty());
        // a container selected by the filter is yielded whole, not traversed
        let val = v!({"a": v!({"b": 1}), "c": 2});
        assert_eq!(_traverse_containers(&val, object_atom), vec![val.clone()]);
        // strings and bytes are leaves, never traversed
        assert!(_traverse_containers(&v!("abc"), int_atom).is_empty());
        assert!(_traverse_containers(&Value::binary(b"abc"), int_atom).is_empty());
        // tuples are sequences
        let val = Value::from((1, (2,)));
        assert_eq!(_traverse_containers(&val, int_atom), vec![v!(1), v!(2)]);
    }

    #[test]
    fn test_get_public_method() {
        let (_env, recs) = test_recs();
        // public methods pass, with their flags
        let method = get_public_method(&recs, "public_plain").unwrap();
        assert!(!method.flags.model);
        let method = get_public_method(&recs, "public_model").unwrap();
        assert!(method.flags.model);

        // private methods and unsafe attribute names are refused
        let err = unwrap_err(get_public_method(&recs, "_private"));
        assert_eq!(
            err.to_string(),
            "Private methods (such as 'res.partner._private') cannot be called remotely.",
        );
        let err = unwrap_err(get_public_method(&recs, "mro"));
        assert_eq!(
            err.to_string(),
            "Private methods (such as 'res.partner.mro') cannot be called remotely.",
        );
        // a private implementation anywhere in the chain is refused
        let err = unwrap_err(get_public_method(&recs, "mixed"));
        assert!(err.to_string().contains("cannot be called remotely"), "{err}");

        // unknown methods
        let err = unwrap_err(get_public_method(&recs, "nope"));
        assert_eq!(err.to_string(), "The method 'res.partner.nope' does not exist");
    }

    #[tokio::test]
    #[should_panic(expected = "unit orm-records")]
    async fn test_call_kw_model_method_takes_no_ids() {
        let (_env, recs) = test_recs();
        // @api.model: the whole argument list goes to the method, no ids are
        // popped; if ids were wrongly popped here, `browse_ids` would return
        // an error instead of reaching the dynamic call. The call itself is
        // the `todo!` of unit orm-records, hence the expected panic.
        let _ = call_kw(&recs, "public_model", &[v!({"name": "x"})], &Object::new()).await;
    }

    #[tokio::test]
    #[should_panic(expected = "unit orm-records")]
    async fn test_call_kw_regular_method_takes_ids() {
        let (_env, recs) = test_recs();
        // a regular method takes args[0] as the ids and passes the rest
        let _ = call_kw(&recs, "public_plain", &[v!([1, 2]), v!("a")], &Object::new()).await;
    }

    #[tokio::test]
    async fn test_call_kw_errors_before_the_call() {
        let (_env, recs) = test_recs();
        // Python: `ids, args = args[0], args[1:]` raises IndexError without ids
        let err = call_kw(&recs, "public_plain", &[], &Object::new()).await.unwrap_err();
        assert_eq!(err.to_string(), "list index out of range");

        // a private method is refused before anything else
        let err = call_kw(&recs, "_private", &[v!([1])], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("cannot be called remotely"), "{err}");
    }

    #[test]
    fn test_split_context() {
        // the context is popped from the kwargs
        let kwargs = vals! {"context": v!({"lang": "fr"}), "other": 1};
        let (kwargs, context) = split_context(&kwargs, &Object::new()).unwrap();
        assert_eq!(kwargs.len(), 1);
        assert!(kwargs.contains_key("other"));
        assert_eq!(context.get("lang").and_then(Value::as_str), Some("fr"));

        // a missing or falsy context becomes an empty one
        let (kwargs, context) = split_context(&vals! {}, &Object::new()).unwrap();
        assert!(kwargs.is_empty() && context.is_empty());
        let (_, context) = split_context(&vals! {"context": null}, &Object::new()).unwrap();
        assert!(context.is_empty());

        // website_id / host_id are merged from the environment context when absent
        let env_context = vals! {"website_id": 3, "host_id": 5, "tz": "UTC"};
        let (_, context) = split_context(&vals! {}, &env_context).unwrap();
        assert_eq!(context.get("website_id").and_then(Value::as_i64), Some(3));
        assert_eq!(context.get("host_id").and_then(Value::as_i64), Some(5));
        assert!(!context.contains_key("tz"));

        // an explicit value wins
        let (_, context) = split_context(&vals! {"context": v!({"website_id": 7})}, &env_context).unwrap();
        assert_eq!(context.get("website_id").and_then(Value::as_i64), Some(7));

        // a falsy environment value is not merged (Python walrus truthiness)
        let env_context = vals! {"website_id": null};
        let (_, context) = split_context(&vals! {}, &env_context).unwrap();
        assert!(!context.contains_key("website_id"));

        // a truthy non-mapping context is the TypeError of Python's dict()
        let err = split_context(&vals! {"context": 42}, &Object::new()).unwrap_err();
        assert!(err.to_string().contains("is not iterable"), "{err}");
    }

    #[test]
    fn test_split_method_params() {
        // execute: no kwargs, all the remaining arguments stay positional
        let (args, kw) = split_method_params("execute", vec![v!(1), v!(2)]).unwrap();
        assert_eq!(args, vec![v!(1), v!(2)]);
        assert!(kw.is_empty());

        // execute_kw accepts (args, kw=None)
        let (args, kw) = split_method_params("execute_kw", vec![v!([1, 2])]).unwrap();
        assert_eq!(args, vec![v!([1, 2])]);
        assert!(kw.is_empty());
        let (args, kw) = split_method_params("execute_kw", vec![v!([1]), v!({"limit": 5})]).unwrap();
        assert_eq!(args, vec![v!([1])]);
        assert_eq!(kw.get("limit").and_then(Value::as_i64), Some(5));
        // a null kwargs is accepted as an empty one
        let (args, kw) = split_method_params("execute_kw", vec![v!([1]), null]).unwrap();
        assert_eq!(args, vec![v!([1])]);
        assert!(kw.is_empty());

        // the unpack errors
        let err = split_method_params("execute_kw", vec![]).unwrap_err();
        assert_eq!(err.to_string(), "not enough values to unpack (expected 2, got 0)");
        let err = split_method_params("execute_kw", vec![v!(1), v!({}), v!(3)]).unwrap_err();
        assert_eq!(err.to_string(), "too many values to unpack (expected 2, got 3)");

        // Python: `raise NameError(f"Method not available {method}")`
        let err = split_method_params("bogus", vec![]).unwrap_err();
        assert_eq!(err.to_string(), "Method not available bogus");
    }

    #[tokio::test]
    async fn test_dispatch_access_denied_on_empty_password() {
        // Python checks the password before anything else
        let params = vec![v!("db"), v!(2), v!(""), v!("res.partner"), v!("read")];
        let err = dispatch("execute", &params).await.unwrap_err();
        assert_eq!(err.exception_type(), "AccessDenied");
        // a null password too
        let params = vec![v!("db"), v!(2), null, v!("res.partner"), v!("read")];
        let err = dispatch("bogus_method_name", &params).await.unwrap_err();
        assert_eq!(err.exception_type(), "AccessDenied");
    }

    #[tokio::test]
    async fn test_dispatch_uid_coercion_and_method_availability() {
        // int(uid) coerces strings, the uid is set on the RPC info, then an
        // unknown method raises NameError
        let params = vec![v!("db"), v!("7"), v!("pw"), v!("res.partner"), v!("read"), v!([1])];
        let (error, uid) = with_rpc_info(None, None, async {
            let err = dispatch("bogus", &params).await.unwrap_err();
            // Python: `threading.current_thread().uid = uid` — done before the
            // NameError, so it is visible after the call
            (err.to_string(), rpc_info().uid)
        })
        .await;
        assert_eq!(error, "Method not available bogus");
        assert_eq!(uid, Some(7));

        // a uid that is not a number is the ValueError of Python's int()
        let params = vec![v!("db"), v!("seven"), v!("pw"), v!("res.partner"), v!("read")];
        let err = dispatch("execute", &params).await.unwrap_err();
        assert!(err.to_string().contains("invalid literal for int()"), "{err}");

        // too few parameters is the unpack ValueError
        let err = dispatch("execute", &[v!("db"), v!(2), v!("pw")]).await.unwrap_err();
        assert!(err.to_string().contains("not enough values to unpack"), "{err}");
    }

    #[tokio::test]
    async fn test_rpc_info_accessors() {
        // outside a scope: everything unset, updates are refused
        assert_eq!(rpc_info(), RpcInfo::default());
        assert!(!update_rpc_info(|info| info.uid = Some(1)));

        // inside a scope: the door values, then in-place updates
        with_rpc_info(Some(2), Some("mydb".to_string()), async {
            let info = rpc_info();
            assert_eq!(info.uid, Some(2));
            assert_eq!(info.dbname.as_deref(), Some("mydb"));
            assert_eq!(info.rpc_model_method, None);
            assert_eq!(info.url, None);
            assert!(update_rpc_info(|info| info.rpc_model_method = Some("res.partner.read".to_string())));
            assert_eq!(rpc_info().rpc_model_method.as_deref(), Some("res.partner.read"));
            // nested values are visible
            assert_eq!(rpc_info().uid, Some(2));
        })
        .await;
        // the scope is closed again
        assert_eq!(rpc_info(), RpcInfo::default());
    }

    #[tokio::test]
    async fn test_model_rpc_services_call() {
        let services = ModelRpcServices;
        // the "common" service dispatches to common::dispatch
        let version = services.call("common", "version", &[]).await.unwrap();
        assert_eq!(version.get("protocol_version").and_then(Value::as_i64), Some(1));

        // "object" (Python's service name) and "model" both reach model::dispatch
        let params = vec![v!("db"), v!(2), v!(""), v!("res.partner"), v!("read")];
        let err = services.call("object", "execute", &params).await.unwrap_err();
        assert_eq!(err.exception_type(), "AccessDenied");
        let err = services.call("model", "execute", &params).await.unwrap_err();
        assert_eq!(err.exception_type(), "AccessDenied");

        // an invalid service name is the ValueError of router.py:143
        let err = services.call("bogus", "version", &[]).await.unwrap_err();
        assert_eq!(err.to_string(), "Invalid service name: bogus");
    }

    #[tokio::test]
    async fn test_model_rpc_services_call_resets_uid_and_dbname() {
        let services = ModelRpcServices;
        // inside an existing scope the door values are reset in place, like
        // Python's `threading.current_thread().uid = None` (router.py:148)
        with_rpc_info(Some(9), Some("db".to_string()), async {
            services.call("common", "version", &[]).await.unwrap();
            let info = rpc_info();
            assert_eq!(info.uid, None);
            assert_eq!(info.dbname, None);
        })
        .await;
    }

    #[tokio::test]
    #[should_panic(expected = "odoo.service.db")]
    async fn test_model_rpc_services_db_service_is_a_todo() {
        let services = ModelRpcServices;
        let _ = services.call("db", "db_exist", &[v!("db")]).await;
    }

    #[tokio::test]
    async fn test_execute_cr_after() {
        assert_eq!(execute_cr_after(v!(1), "read", "res.partner").unwrap(), v!(1));
        // Python logs `cannot return None!`; the result stays None either way
        assert_eq!(execute_cr_after(null, "read", "res.partner").unwrap(), null);
    }
}
