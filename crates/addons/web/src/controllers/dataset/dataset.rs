//! Port of `odoo/addons/web/controllers/dataset.py` (unit web-ctl-dataset).
//!
//! The `DataSet` controller: `/web/dataset/call_kw` and `/web/dataset/call_button`,
//! the RPC entry points the web client uses. `odoo.service.model.call_kw` lives
//! in the `odoo-service` crate (unit service-rpc), which the `web` addon does
//! not depend on (yet): the call sites are `todo!()` — see the status file.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::root::request_opt;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};

use super::{jsonrpc_result, merged_params, required_array, required_object, required_string};

/// `DataSet._call_kw_readonly(rule, args)`: whether the model method the
/// JSON-RPC params ask for is `@api.readonly` (`routing_map.py:172`). Python
/// reads the global `request`; the port reads the task-local one, because a
/// `Readonly::Dynamic` receives only the route and its bound arguments.
fn call_kw_readonly(_rule: &Route, _args: &RouteArgs) -> bool {
    let Some(req) = request_opt() else { return false };
    // Python: `params = request.get_json_data()['params']`,
    // `request.registry[params['model']]` — a missing key raises `NotFound`
    // (HTTP 404); a `Readonly::Dynamic` cannot raise, so those fall back to a
    // read/write cursor (the call itself fails on the missing model anyway).
    let Ok(json_data) = req.get_json_data() else { return false };
    let Some(params) = json_data.get("params") else { return false };
    let Some(model_name) = params.get("model").and_then(Value::as_str) else { return false };
    let Some(method_name) = params.get("method").and_then(Value::as_str) else { return false };
    let Some(registry) = req.registry() else { return false };
    let Some(model_class) = registry.get(model_name) else { return false };
    // Python: walk the MRO for the first implementation carrying `_readonly`
    // (`@api.readonly`); the flags of the chain are most-derived first.
    let Some(chain) = model_class.method_chain(method_name) else { return false };
    chain.0.iter().any(|method| method.flags.readonly)
}

/// The routes of `dataset.py`, in declaration order (each path of the Python
/// decorator is one route here).
pub fn defs() -> Vec<Route> {
    vec![
        // DataSet.call_kw
        Route {
            path: "/web/dataset/call_kw",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Dynamic(call_kw_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(call_kw),
        },
        Route {
            path: "/web/dataset/call_kw/<path:path>",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Dynamic(call_kw_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(call_kw),
        },
        // DataSet.call_button
        Route {
            path: "/web/dataset/call_button",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Dynamic(call_kw_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(call_button),
        },
        Route {
            path: "/web/dataset/call_button/<path:path>",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Dynamic(call_kw_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(call_button),
        },
    ]
}

/// `call_kw(model, method, args, kwargs, path=None)`: invoke the model method
/// the JSON-RPC params describe, with the rights of the current user.
async fn call_kw(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let model = required_string(&params, "model", "call_kw")?;
    let method = required_string(&params, "method", "call_kw")?;
    let call_args = required_array(&params, "args", "call_kw")?;
    let kwargs = required_object(&params, "kwargs", "call_kw")?;

    // Python: `if path != f'{model}.{method}': threading.current_thread()
    //     .rpc_model_method = f'{model}.{method}'` — the port has no thread
    // attributes to annotate (dropped, see the status file).

    let env = req.env()?;
    let result = service_call_kw(&env, &model, &method, call_args, kwargs).await?;
    jsonrpc_result(req, &result)
}

/// `call_button(model, method, args, kwargs, path=None)`: invoke the model
/// method and clean up the action it returns (`False` when it is not one).
async fn call_button(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let model = required_string(&params, "model", "call_button")?;
    let method = required_string(&params, "method", "call_button")?;
    let call_args = required_array(&params, "args", "call_button")?;
    let kwargs = required_object(&params, "kwargs", "call_button")?;

    let env = req.env()?;
    let action = service_call_kw(&env, &model, &method, call_args, kwargs).await?;
    // Python: `isinstance(action, dict) and action.get('type') != ''` — a
    // missing `type` is `None`, which compares different from `''`.
    let is_action_dict = action
        .as_object()
        .is_some_and(|dict| dict.get("type").and_then(Value::as_str) != Some(""));
    if is_action_dict {
        // Python: `clean_action(action, env=request.env)` — `utils.py` is the
        // web-ctl-session unit's file.
        let _ = &env;
        todo!("TODO(port): dataset.py:40 uses utils.clean_action (unit web-ctl-session)")
    }
    jsonrpc_result(req, &Value::Bool(false))
}

/// `odoo.service.model.call_kw(model, name, args, kwargs)` (service/model.py):
/// check that `name` is a public method, split the ids off `args` when the
/// method is not `@api.model`, extract the `context` of the kwargs and call.
///
/// The `odoo-service` crate sits above `odoo-http` and the `web` addon crate
/// does not depend on it (yet); the integrator adds the dependency and
/// replaces this with `odoo_service::model::call_kw`.
async fn service_call_kw(
    env: &odoo_orm::environments::Environment,
    model_name: &str,
    name: &str,
    args: Vec<Value>,
    kwargs: Object,
) -> OdooResult<Value> {
    let _ = (env, model_name, name, args, kwargs);
    todo!("TODO(port): dataset.py:32 uses odoo.service.model.call_kw (unit service-rpc; the web addon needs the odoo-service dependency)")
}
