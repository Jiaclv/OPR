//! Port of `odoo/addons/web/controllers/action.py` (unit web-ctl-dataset).
//!
//! The `Action` controller: `/web/action/load`, `/web/action/run` and
//! `/web/action/load_breadcrumbs`, the action shortcuts of the web client.
//! Python also defines `MissingActionError` (a `UserError` subclass): the
//! port raises plain `OdooError::UserError` for it.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_orm::identifiers::Id;

use super::{jsonrpc_result, merged_params, required_kw, ret_records, ret_value};

/// The routes of `action.py`, in declaration order.
pub fn defs() -> Vec<Route> {
    vec![
        // Action.load
        Route {
            path: "/web/action/load",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(load),
        },
        // Action.run
        Route {
            path: "/web/action/run",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(run),
        },
        // Action.load_breadcrumbs
        Route {
            path: "/web/action/load_breadcrumbs",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(load_breadcrumbs),
        },
    ]
}

/// `load(action_id, context=None)`: retrieve and clean the action of the given
/// id (integer, xmlid or action path).
async fn load(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let action_id = required_kw(&params, "action_id", "load")?.clone();
    let context = params.get("context").cloned().unwrap_or(null);
    let result = load_impl(req, action_id, context).await?;
    jsonrpc_result(req, &result)
}

/// The body of `load`; `load_breadcrumbs` calls it directly (Python
/// `self.load(...)` keeps the raw return value there).
async fn load_impl(req: &Request, action_id: Value, context: Value) -> OdooResult<Value> {
    if context.is_truthy() {
        // Python: `request.update_context(**context)`
        req.update_context(Object::from_value(&context)?)?;
    }
    let env = req.env()?;
    let actions = env.model("ir.actions.actions");

    // Python: `action_id = int(action_id)`; on ValueError resolve by xmlid or
    // by path, turning every failure into a MissingActionError.
    let original = action_id.clone();
    let action_id: Id = match Id::from_value(&original) {
        Ok(id) => id,
        Err(_) => {
            let resolved = resolve_action_id(req, &actions, &original).await;
            resolved.map_err(|_| missing_action_error(&original, true))?
        }
    };

    // Python: `base_action = Actions.browse([action_id]).sudo().read(['type'])`
    let base_action = ret_value(
        actions
            .browse(vec![action_id.clone()])
            .sudo(true)
            .call("read", &[v!(["type"])], &Object::new())
            .await?,
    );
    // Python: `if not base_action: raise MissingActionError(...does not exist)`
    let first = base_action.idx(0).cloned().unwrap_or(null);
    if !base_action.is_truthy() {
        return Err(missing_action_error(&action_id.to_value(), false));
    }
    // Python: `action_type = base_action[0]['type']`
    let action_type =
        String::from_value(first.get("type").ok_or_else(|| OdooError::internal("KeyError: 'type'"))?)?;

    if action_type == "ir.actions.act_window" {
        let result = ret_value(
            env.model("ir.actions.act_window")
                .sudo(true)
                .browse(vec![action_id.clone()])
                .call("_get_action_dict", &[], &Object::new())
                .await?,
        );
        if !result.is_truthy() {
            return Ok(Value::Bool(false));
        }
        // Python: `return clean_action(result, env=request.env) if result else False`
        let mut action_object = result
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("the act_window action dict is not a dict"))?;
        let cleaned = crate::controllers::session::utils::clean_action(&mut action_object, &env).await?;
        return Ok(Value::Object(cleaned));
    }
    let result = ret_value(
        env.model(&action_type)
            .sudo(true)
            .browse(vec![action_id])
            .call("read", &[], &Object::new())
            .await?,
    );
    if !result.is_truthy() {
        return Ok(Value::Bool(false));
    }
    // Python: `return clean_action(result[0], env=request.env) if result else False`
    let mut action_object = result
        .idx(0)
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| OdooError::internal("the action read() did not return a dict"))?;
    let cleaned = crate::controllers::session::utils::clean_action(&mut action_object, &env).await?;
    Ok(Value::Object(cleaned))
}

/// `MissingActionError(_("The action “%s” does not exist[.]", action_id))`:
/// the two messages of the Python file (the resolve failure carries the
/// trailing period, the empty-read one does not).
fn missing_action_error(action_id: &Value, with_period: bool) -> OdooError {
    if with_period {
        OdooError::user(format!(
            "The action \u{201c}{}\u{201d} does not exist.",
            action_id.to_string()
        ))
    } else {
        OdooError::user(format!(
            "The action \u{201c}{}\u{201d} does not exist",
            action_id.to_string()
        ))
    }
}

/// The `except ValueError` branch of `load`: resolve `action_id` by xmlid
/// (`env.ref`) or by action path (`Actions.sudo().search([('path', ...)])`).
async fn resolve_action_id(
    req: &Request,
    actions: &odoo_orm::records::Records,
    action_id: &Value,
) -> OdooResult<Id> {
    let action_id_str = action_id.to_string();
    let env = req.env()?;
    if action_id_str.contains('.') {
        // Python: `action = request.env.ref(action_id)` — a missing ref raises
        let action = env
            .ref_(&action_id_str, true)
            .await?
            .ok_or_else(|| OdooError::internal(format!("No such record: {action_id_str}")))?;
        // Python: `assert action._name.startswith('ir.actions.')`
        if !action.model_name().starts_with("ir.actions.") {
            return Err(OdooError::internal(format!(
                "assert action._name.startswith('ir.actions.'): _name is {}",
                action.model_name(),
            )));
        }
        action.id()
    } else {
        // Python: `action = Actions.sudo().search([('path', '=', action_id)], limit=1)`
        let action = ret_records(
            actions
                .sudo(true)
                .call(
                    "search",
                    &[v!([v!(["path", "=", action_id_str.as_str()])])],
                    &vals! {"limit": 1},
                )
                .await?,
        )?;
        // Python: `assert action`
        if action.is_empty() {
            return Err(OdooError::internal("assert action"));
        }
        action.id()
    }
}

/// `run(action_id, context=None)`: execute the server action and clean up the
/// action it returns (`False` when the result is not an action dict).
async fn run(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let action_id = required_kw(&params, "action_id", "run")?.clone();
    let context = params.get("context").cloned().unwrap_or(null);
    if context.is_truthy() {
        req.update_context(Object::from_value(&context)?)?;
    }
    let env = req.env()?;
    let action_id = Id::from_value(&action_id)?;
    let action = env.model("ir.actions.server").browse(vec![action_id]);
    let result = ret_value(action.call("run", &[], &Object::new()).await?);
    // Python: `clean_action(result, env=action.env) if isinstance(result, dict) and result else False`
    if result.as_object().is_some_and(|dict| !dict.is_empty()) {
        let mut action_object = result.as_object().cloned().expect("checked above");
        let cleaned = crate::controllers::session::utils::clean_action(&mut action_object, &action.env()).await?;
        return jsonrpc_result(req, &Value::Object(cleaned));
    }
    jsonrpc_result(req, &Value::Bool(false))
}

/// `load_breadcrumbs(actions)`: the display names of the breadcrumb of an
/// action chain (the `action`/`model` dicts the client sends).
async fn load_breadcrumbs(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let actions = super::required_array(&params, "actions", "load_breadcrumbs")?;

    let mut results: Vec<Value> = Vec::new();
    for (idx, action) in actions.iter().enumerate() {
        let record_id = action.get("resId").cloned().unwrap_or(null);
        match breadcrumb_entry(req, action, &record_id, idx, &actions).await {
            Ok(entry) => results.push(entry),
            // Python: `except (MissingActionError, MissingError, AccessError) as exc:`
            Err(exc)
                if matches!(
                    exc,
                    OdooError::UserError(_) | OdooError::MissingError(_) | OdooError::AccessError(_)
                ) =>
            {
                results.push(v!({"error": exc.to_string()}))
            }
            Err(exc) => return Err(exc),
        }
    }
    jsonrpc_result(req, &Value::from(results))
}

/// One iteration of the `load_breadcrumbs` loop (the `try` body of the Python
/// `for`): returns the result entry, raising for the uncatchable errors.
#[allow(clippy::too_many_arguments)]
async fn breadcrumb_entry(
    req: &Request,
    action: &Value,
    record_id: &Value,
    idx: usize,
    actions: &[Value],
) -> OdooResult<Value> {
    let env = req.env()?;
    if action.get("action").is_some_and(Value::is_truthy) {
        // Python: `act = self.load(action.get('action'))`
        let mut act = load_impl(req, action.get("action").cloned().unwrap_or(null), null).await?;
        if dict_key(&act, "type")?.as_str() == Some("ir.actions.server") {
            // Python: `if act['path']:` — direct indexing
            let path = dict_key(&act, "path")?;
            if path.is_truthy() {
                // Python: `act = request.env['ir.actions.server'].browse(act['id']).run()`
                let id = dict_key(&act, "id")?.clone();
                let server_action = env
                    .model("ir.actions.server")
                    .browse(vec![Id::from_value(&id)?]);
                act = ret_value(server_action.call("run", &[], &Object::new()).await?);
            } else {
                return Ok(v!({"error": "A server action must have a path to be restored"}));
            }
        }
        if !act.get("display_name").map(Value::is_truthy).unwrap_or(false) {
            // Python: `act['display_name'] = act['name']` — item assignment on
            // a non-dict is a TypeError there
            let name = dict_key(&act, "name")?.clone();
            dict_set(&mut act, "display_name", name)?;
        }
        // Python: client actions don't have multi-record views, so we can't go
        // further to the next controller
        let is_client = dict_key(&act, "type")?.as_str() == Some("ir.actions.client");
        let next_action = actions.get(idx + 1).and_then(|next| next.get("action")).cloned().unwrap_or(null);
        let same_next_action =
            idx + 1 < actions.len() && action.get("action").cloned().unwrap_or(null).py_eq(&next_action);
        if is_client && idx + 1 < actions.len() && same_next_action {
            return Ok(v!({"error": "Client actions don't have multi-record views"}));
        }
        if record_id.is_truthy() {
            // some actions may not have a res_model (e.g. a client action)
            if record_id.as_str() == Some("new") {
                return Ok(v!({"display_name": "New"}));
            } else if dict_key(&act, "res_model")?.is_truthy() {
                let res_model = String::from_value(dict_key(&act, "res_model")?)?;
                let record = env.model(&res_model).browse(vec![Id::from_value(record_id)?]);
                record.call("read", &[v!(["display_name"])], &Object::new()).await?;
                let display_name = record.get("display_name").await?;
                return Ok(v!({"display_name": display_name}));
            } else {
                let display_name = dict_key(&act, "display_name")?.clone();
                return Ok(v!({"display_name": display_name}));
            }
        }
        if dict_key(&act, "res_model")?.is_truthy()
            && dict_key(&act, "type")?.as_str() != Some("ir.actions.client")
        {
            // Python: `request.env[act['res_model']].check_access('read')`
            let res_model = String::from_value(dict_key(&act, "res_model")?)?;
            env.model(&res_model).call("check_access", &[v!("read")], &Object::new()).await?;
            // action shouldn't be available on its own if it doesn't have
            // multi-record views
            let views = dict_key(&act, "views")?.clone();
            let has_non_form_view = views.as_slice().is_some_and(|views| {
                views.iter().any(|view| {
                    let kind = view.idx(1).map(Value::to_string).unwrap_or_default();
                    kind != "form" && kind != "search"
                })
            });
            let name = if has_non_form_view {
                dict_key(&act, "display_name")?.clone()
            } else {
                null
            };
            return Ok(v!({"display_name": name}));
        }
        let display_name = dict_key(&act, "display_name")?.clone();
        return Ok(v!({"display_name": display_name}));
    }
    if action.get("model").is_some_and(Value::is_truthy) {
        // Python: `Model = request.env[action.get('model')]`
        let model_name = String::from_value(action.get("model").unwrap_or(&null))?;
        let model = env.model(&model_name);
        if record_id.is_truthy() {
            if record_id.as_str() == Some("new") {
                return Ok(v!({"display_name": "New"}));
            }
            let record = model.browse(vec![Id::from_value(record_id)?]);
            record.call("read", &[v!(["display_name"])], &Object::new()).await?;
            let display_name = record.get("display_name").await?;
            return Ok(v!({"display_name": display_name}));
        }
        // Python: `raise BadRequest('Actions with a model should also have a resId')`
        // — werkzeug's 400 has no `OdooError` variant; an internal error (500)
        // stands in for it (see the status file).
        return Err(OdooError::internal("Actions with a model should also have a resId"));
    }
    // Python: `raise BadRequest('Actions should have either an action (id or path) or a model')`
    Err(OdooError::internal("Actions should have either an action (id or path) or a model"))
}

/// `action[key]`: a `KeyError`-like error for the missing keys of an action
/// dict (Python's direct indexing).
fn dict_key<'a>(dict: &'a Value, key: &str) -> OdooResult<&'a Value> {
    dict.get(key).ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
}

/// `action[key] = value` — item assignment on the action dict.
fn dict_set(dict: &mut Value, key: &str, value: Value) -> OdooResult<()> {
    match dict {
        Value::Object(object) => {
            object.insert(key.to_string(), value);
            Ok(())
        }
        other => Err(OdooError::internal(format!(
            "'{}' object does not support item assignment",
            other.type_name(),
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two messages of `MissingActionError` (they differ by the trailing
    /// period).
    #[test]
    fn test_missing_action_error_messages() {
        let with_period = missing_action_error(&Value::from("crm.appointment"), true);
        assert_eq!(
            with_period.to_string(),
            "The action \u{201c}crm.appointment\u{201d} does not exist."
        );
        assert!(matches!(with_period, OdooError::UserError(_)));
        let without_period = missing_action_error(&Value::Int(42), false);
        assert_eq!(
            without_period.to_string(),
            "The action \u{201c}42\u{201d} does not exist"
        );
    }

    /// `dict_key` / `dict_set`: the direct-indexing semantics of the action
    /// dicts.
    #[test]
    fn test_dict_key_and_set() {
        let action = v!({"type": "ir.actions.act_window", "name": "Partners"});
        assert_eq!(dict_key(&action, "name").unwrap(), &Value::from("Partners"));
        assert!(matches!(dict_key(&action, "views"), Err(OdooError::Internal(_))));

        let mut action = v!({"name": "Partners"});
        dict_set(&mut action, "display_name", Value::from("Partners")).unwrap();
        assert_eq!(action.get("display_name"), Some(&Value::from("Partners")));
        let mut not_a_dict = Value::Bool(false);
        assert!(dict_set(&mut not_a_dict, "x", Value::Int(1)).is_err());
    }

    /// The `views` test of a breadcrumb entry: a non-form/non-search view
    /// makes the action browsable.
    #[test]
    fn test_views_predicate_shape() {
        let views = v!([v!([false, "list"]), v!([1, "form"])]);
        let has_non_form_view = views.as_slice().is_some_and(|views| {
            views.iter().any(|view| {
                let kind = view.idx(1).map(Value::to_string).unwrap_or_default();
                kind != "form" && kind != "search"
            })
        });
        assert!(has_non_form_view);
        let views = v!([v!([1, "form"]), v!([2, "search"])]);
        let has_non_form_view = views.as_slice().is_some_and(|views| {
            views.iter().any(|view| {
                let kind = view.idx(1).map(Value::to_string).unwrap_or_default();
                kind != "form" && kind != "search"
            })
        });
        assert!(!has_non_form_view);
    }
}
