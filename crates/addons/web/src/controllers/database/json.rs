//! Port of `odoo/addons/web/controllers/json.py` (unit web-ctl-database).
//!
//! The `WebJsonController`: the experimental `/json` routes that render the
//! JSON representation of a (window) action's views, plus the module-level
//! helpers `get_view_id_and_type`, `get_default_domain`, `get_date_domain`
//! and `get_groupby`.
//!
//! The controller reads the (window) action of the subpath through
//! `controllers.utils.get_action_triples` (unit web-ctl-session) and every
//! model call is dynamic (`Records::call`), like the Python. The redirect
//! URLs are built with a port of `urllib.parse.urlencode` (below), and the
//! view arches are parsed with the repository-wide XML tree
//! (`odoo_tools::xml_utils`, the port of the lxml model).
//!
//! The handler of the `auth='bearer'` route carries `bearer_scope='rpc'` in
//! its `routing` map, `restore`'s `max_content_length` equivalent is the
//! empty map of the route (see `super::defs`).

use std::collections::BTreeSet;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use odoo_orm::utils::check_object_name;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, BoxedHandler, Readonly, Route, RouteArgs, RouteType};
use odoo_tools::date_utils::RelativeDelta;
use odoo_tools::safe_eval::{const_eval, safe_eval};
use odoo_tools::xml_utils::xpath::xpath_elements;
use odoo_tools::xml_utils::{XmlTree, XmlNode};

/// `HTTPStatus.TEMPORARY_REDIRECT`.
const TEMPORARY_REDIRECT: u16 = 307;

//
// The WebJsonController (json.py:28).
//

/// `WebJsonController.web_json(self, subpath, **kwargs)` —
/// `/json/<path:subpath>` (for /json, the route should work in a browser,
/// therefore type=http).
async fn web_json(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    check_json_route_active(req).await?;
    let subpath = args.path.str("subpath")?;
    // request.redirect(f'/json/1/{subpath}?{urlencode(kwargs)}', HTTPStatus.TEMPORARY_REDIRECT)
    let location = format!("/json/1/{subpath}?{}", url_encode(&args.kwargs, ""));
    req.redirect(&location, TEMPORARY_REDIRECT, true).await
}

/// `WebJsonController.web_json_1(self, subpath, **kwargs)` —
/// `/json/1/<path:subpath>` (`auth='bearer'`, `bearer_scope='rpc'`).
///
/// Simple JSON representation of the views.
///
/// Get the JSON representation of the action/view as it would be shown
/// in the web client for the same /odoo `subpath`.
///
/// Behaviour:
/// - When, the action resolves to a pair (Action, id), `form` view_type.
///   Otherwise when it resolves to (Action, None), use the given view_type
///   or the preferred one.
/// - View form uses `web_read`.
/// - If a groupby is given, use a read group.
///   Views pivot, graph redirect to a canonical URL with a groupby.
/// - Otherwise use a search read.
/// - If any parameter is missing, redirect to the canonical URL (one where
///   all parameters are set).
///
/// :param subpath: Path to the (window) action to execute
/// :param view_type: View type from which we generate the parameters
/// :param domain: The domain for searches
/// :param offset: Offset for search
/// :param limit: Limit for search
/// :param groupby: Comma-separated string; when set, executes a `web_read_group`
///                 and groups by the given fields
/// :param fields: Comma-separates aggregates for the "group by" query
/// :param start_date: When applicable, minimum date (inclusive bound)
/// :param end_date: When applicable, maximum date (exclusive bound)
async fn web_json_1(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    check_json_route_active(req).await?;
    let env = req.env()?;
    // if not request.env.user.has_group('base.group_allow_export'):
    let has_group = ret_value(
        env.user()
            .call("has_group", &[Value::from("base.group_allow_export")], &Object::new())
            .await?,
    )?;
    if !has_group.is_truthy() {
        // raise AccessError(request.env._("You need export permissions to use the /json route"))
        return Err(OdooError::access("You need export permissions to use the /json route"));
    }

    let subpath = args.path.str("subpath")?;
    let mut kwargs = args.kwargs;
    // redirect when the computed kwargs and the kwargs from the URL are different
    let param_list: Vec<String> = kwargs.keys().cloned().collect();

    // Get the action
    let (action, context, eval_context, record_id) = get_action(req, subpath).await?;
    web_json_1_query(req, subpath, &mut kwargs, &param_list, action, context, eval_context, record_id).await
}

/// The body of `web_json_1` after `self._get_action(subpath)` (a separate
/// function only to keep the two halves readable).
#[allow(clippy::too_many_arguments)]
async fn web_json_1_query(
    req: &Request,
    subpath: &str,
    kwargs: &mut Object,
    param_list: &[String],
    action: Records,
    context: Object,
    mut eval_context: Object,
    record_id: Value,
) -> OdooResult<Response> {
    let env = req.env()?;

    // Get the view
    let mut view_type = kwargs.opt_string("view_type")?.filter(|view_type| !view_type.is_empty());
    if view_type.is_none() && record_id.is_truthy() {
        view_type = Some("form".to_string());
    }
    let (view_id, view_type) = get_view_id_and_type(&action, view_type).await?;
    let model = env.try_model(&res_model(&action).await?)?.with_context(ContextReplace(context.clone()));
    let view = ret_value(
        model
            .call("get_view", &[view_id, Value::from(view_type.clone())], &Object::new())
            .await?,
    )?;
    let spec_value = ret_value(model.call("_get_fields_spec", &[view.clone()], &Object::new()).await?)?;
    let mut spec = spec_value
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal("TypeError: '_get_fields_spec' did not return a dict"))?;

    // Simple case: form view with record
    if view_type == "form" || record_id.is_truthy() {
        if let Some(redirect) = check_redirect(req, subpath, param_list, kwargs).await? {
            return Ok(redirect);
        }
        if !record_id.is_truthy() {
            // raise BadRequest(env._("Missing record id"))
            return Err(OdooError::user("Missing record id"));
        }
        // model.browse(int(record_id)).web_read(spec)[0]
        let record = model.browse(py_int(&record_id)?);
        let read = ret_value(
            record
                .call("web_read", &[Value::Object(spec.clone())], &Object::new())
                .await?,
        )?;
        let res = read
            .as_slice()
            .and_then(|items| items.first())
            .cloned()
            .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
        return req.make_json_response(&res, Default::default(), None, 200).await;
    }

    // Find domain and limits
    let mut domains: Vec<Domain> = Vec::new();
    // safe_eval(action.domain or '[]', eval_context)
    let action_domain = action.get("domain").await?;
    let action_domain = if action_domain.is_truthy() {
        action_domain.to_string()
    } else {
        "[]".to_string()
    };
    let action_domain = safe_eval(&action_domain, Some(&mut eval_context), "eval", None)?;
    domains.push(Domain::new(&action_domain)?);
    if kwargs.contains_key("domain") {
        // for the user-given domain, use only literal-eval instead of safe_eval
        let user_domain = const_eval(&kwarg_or_empty_list(kwargs, "domain")?)?;
        domains.push(Domain::new(&user_domain)?);
    } else {
        let default_domain = get_default_domain(&model, &action, &context, &mut eval_context).await?;
        if default_domain.is_truthy() && !Domain::new(&default_domain)?.is_true() {
            kwargs.insert("domain".into(), Value::from(default_domain.py_repr()));
        }
        domains.push(Domain::new(&default_domain)?);
    }
    // except ValueError: raise BadRequest(exc.args[0]) — the port has no 400
    // error variant; the ValueError messages surface as user errors (422).
    let limit_value = py_int(kwargs.get("limit").unwrap_or(&Value::Int(0)))?;
    let mut limit = Value::Int(limit_value);
    if limit_value == 0 {
        // `int(kwargs.get('limit', 0)) or action.limit`
        limit = action.get("limit").await?;
    }
    let offset = py_int(kwargs.get("offset").unwrap_or(&Value::Int(0)))?;
    if !kwargs.contains_key("offset") {
        kwargs.insert("offset".into(), Value::Int(offset));
    }
    if !kwargs.contains_key("limit") {
        kwargs.insert("limit".into(), limit.clone());
    }

    // Additional info from the view. The XML tree is an sxd document (not
    // Send), so every use of it happens here, between two await points: the
    // date domain (below) and the groupby/fields of the view are computed
    // from the tree at once.
    let arch = view
        .get("arch")
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("KeyError: 'arch'"))?
        .to_string();
    let (date_domain, groupby, fields) = {
        let view_tree = XmlTree::parse_str(&arch)?;
        let view_root = view_tree.root_element().expect("a view arch has a root");

        // Add date domain for some view types
        let date_domain = if matches!(view_type.as_str(), "calendar" | "gantt" | "cohort") {
            let (start_date, end_date) = match (kwargs.get("start_date"), kwargs.get("end_date")) {
                (Some(start), Some(end)) => (Some(iso_date(start)?), Some(iso_date(end)?)),
                // except KeyError: start_date = end_date = None
                _ => (None, None),
            };
            let date_domain = get_date_domain(start_date, end_date, &view_root)?;
            if !kwargs.contains_key("start_date") || !kwargs.contains_key("end_date") {
                // kwargs.update({'start_date': date_domain[0][2].isoformat(),
                //                'end_date': date_domain[1][2].isoformat()})
                kwargs.insert("start_date".into(), Value::from(triple_date(&date_domain, 0)?));
                kwargs.insert("end_date".into(), Value::from(triple_date(&date_domain, 1)?));
            }
            Some(date_domain)
        } else {
            None
        };

        // Group by
        let (groupby, fields) = get_groupby(
            &view_root,
            kwargs.get("groupby").and_then(Value::as_str),
            kwargs.get("fields").and_then(Value::as_str),
        );
        (date_domain, groupby, fields)
    };
    if let Some(date_domain) = date_domain {
        domains.push(Domain::new(&date_domain)?);
    }

    // Add explicitly activity fields for an activity view
    if view_type == "activity" {
        domains.push(Domain::new(&v!([v!(["activity_ids", "!=", false])]))?);
        // add activity fields
        let class = env.registry().get_model(model.model_name())?;
        for (field_name, _field) in class.fields.iter() {
            if field_name.starts_with("activity_") && !spec.contains_key(field_name.as_str()) {
                // model.has_field_access(field, 'read') — the Python passes the
                // Field object, the port passes the field name (deviation).
                let access = ret_value(
                    model
                        .call("has_field_access", &[Value::from(field_name), Value::from("read")], &Object::new())
                        .await?,
                )?;
                if access.is_truthy() {
                    spec.insert(field_name.clone(), v!({}));
                }
            }
        }
    }

    // Group by — the groupby/fields of the view were computed from the tree
    // above (the spec/kwargs mutations below stay in the Python's order,
    // after the activity fields).
    let aggregates = match &fields {
        Some(fields) if !fields.is_empty() => {
            // f"{fname}:{model._fields[fname].aggregator}" if ':' not in fname else fname
            let mut aggregates = Vec::with_capacity(fields.len());
            for fname in fields {
                let fname = fname
                    .as_str()
                    .ok_or_else(|| OdooError::internal("TypeError: sequence item: expected str instance, NoneType found"))?;
                if fname.contains(':') {
                    aggregates.push(fname.to_string());
                } else {
                    let class = env.registry().get_model(model.model_name())?;
                    let field = class
                        .fields
                        .get(fname)
                        .ok_or_else(|| OdooError::internal(format!("KeyError: {fname:?}")))?;
                    let aggregator = field.aggregator.clone().unwrap_or_else(|| "None".to_string());
                    aggregates.push(format!("{fname}:{aggregator}"));
                }
            }
            aggregates
        }
        _ => vec!["__count".to_string()],
    };

    if groupby.is_some() && !kwargs.get("groupby").map(|v| v.is_truthy()).unwrap_or(false) {
        // add arguments to kwargs
        let joined = py_join_comma(groupby.as_deref().unwrap_or_default())?;
        kwargs.insert("groupby".into(), Value::from(joined));
        if !kwargs.contains_key("fields") && fields.as_ref().is_some_and(|fields| !fields.is_empty()) {
            let joined = py_join_comma(fields.as_deref().unwrap_or_default())?;
            kwargs.insert("fields".into(), Value::from(joined));
        }
    }
    if groupby.is_none() && fields.as_ref().is_some_and(|fields| !fields.is_empty()) {
        // add fields to the spec
        for field in fields.unwrap_or_default() {
            let key = field
                .as_str()
                .ok_or_else(|| OdooError::internal("TypeError: 'NoneType' object is not hashable"))?;
            spec.entry(key.to_string()).or_insert(v!({}));
        }
    }

    // Last checks before the query
    if let Some(redirect) = check_redirect(req, subpath, param_list, kwargs).await? {
        return Ok(redirect);
    }
    let domain = Domain::and_all(domains);
    let domain_value = Value::from_vec(domain.iter_legacy());
    // Reading a group or a list
    let res = if groupby.as_ref().is_some_and(|groupby| !groupby.is_empty()) {
        let read_group_kwargs = vals! {
            "aggregates": Value::from_vec(aggregates),
            "groupby": Value::from_vec(groupby.unwrap_or_default()),
            "limit": limit,
        };
        let mut res = ret_value(model.call("web_read_group", &[domain_value], &read_group_kwargs).await?)?;
        // pop '__domain' key — for value in res['groups']: del value['__extra_domain']
        let res_obj = res
            .as_object_mut()
            .ok_or_else(|| OdooError::internal("web_read_group did not return a dict"))?;
        let groups = res_obj
            .get_mut("groups")
            .ok_or_else(|| OdooError::internal("KeyError: 'groups'"))?;
        for value in groups
            .as_array_mut()
            .ok_or_else(|| OdooError::internal("res['groups'] is not a list"))?
        {
            let group = value
                .as_object_mut()
                .ok_or_else(|| OdooError::internal("res['groups'] items are not dicts"))?;
            if group.shift_remove("__extra_domain").is_none() {
                return Err(OdooError::internal("KeyError: '__extra_domain'"));
            }
        }
        res
    } else {
        let search_kwargs = vals! {"limit": limit, "offset": Value::Int(offset)};
        ret_value(
            model
                .call("web_search_read", &[domain_value, Value::Object(spec)], &search_kwargs)
                .await?,
        )?
    };
    req.make_json_response(&res, Default::default(), None, 200).await
}

/// The `check_redirect` closure of `web_json_1`: redirect to the canonical
/// URL when the computed kwargs and the kwargs from the URL are different.
async fn check_redirect(
    req: &Request,
    subpath: &str,
    param_list: &[String],
    kwargs: &Object,
) -> OdooResult<Option<Response>> {
    // when parameters were added, redirect
    let before: BTreeSet<&String> = param_list.iter().collect();
    let after: BTreeSet<&String> = kwargs.keys().collect();
    if before == after {
        return Ok(None);
    }
    // for domains, make chars as safe
    let encoded_kwargs = url_encode(kwargs, "()[], '\"");
    Ok(Some(
        req.redirect(&format!("/json/1/{subpath}?{encoded_kwargs}"), TEMPORARY_REDIRECT, true).await?,
    ))
}

/// `action.res_model` (an `AttributeError` of the Python when missing).
async fn res_model(action: &Records) -> OdooResult<String> {
    action
        .get("res_model")
        .await?
        .as_str()
        .map(String::from)
        .ok_or_else(|| OdooError::internal("'NoneType' object is not subscriptable"))
}

/// `kwargs.get(key) or '[]'` as an expression string for the literal eval.
fn kwarg_or_empty_list(kwargs: &Object, key: &str) -> OdooResult<String> {
    Ok(match kwargs.get(key) {
        Some(value) if value.is_truthy() => value.to_string(),
        _ => "[]".to_string(),
    })
}

/// `WebJsonController._check_json_route_active` (json.py:201): experimental
/// route, only enabled in demo mode or when explicitly set.
pub(crate) async fn check_json_route_active(req: &Request) -> OdooResult<()> {
    let env = req.env()?;
    // request.env.ref('base.module_base').demo
    let demo = match env.ref_("base.module_base", true).await? {
        Some(base_module) => base_module.get("demo").await?.is_truthy(),
        None => false,
    };
    // request.env['ir.config_parameter'].sudo().get_bool('web.json.enabled')
    let enabled = ret_value(
        env.try_model("ir.config_parameter")?
            .sudo(true)
            .call("get_bool", &[Value::from("web.json.enabled")], &Object::new())
            .await?,
    )?;
    if !(demo || enabled.is_truthy()) {
        // raise NotFound()
        return Err(req.not_found(None));
    }
    Ok(())
}

/// `get_action_triples(request.env, subpath, start_pos=1)` of
/// `controllers/utils.py`: the `(active_id, action, record_id)` triples of
/// the /odoo subpath. The Python wraps the call in a generator converting
/// `ValueError` into a `BadRequest`; the port's `ValueError` family is
/// `OdooError::Internal` (a 500 — see the status file, Deviations).
async fn get_action_triples(req: &Request, subpath: &str) -> OdooResult<Vec<(Value, Records, Value)>> {
    let env = req.env()?;
    crate::controllers::session::get_action_triples(&env, subpath, 1).await
}

/// `WebJsonController._get_action` (json.py:207): resolve the action of the
/// subpath and build the evaluation context of its domains.
async fn get_action(req: &Request, subpath: &str) -> OdooResult<(Records, Object, Object, Value)> {
    let env = req.env()?;
    let triples = get_action_triples(req, subpath).await?;
    let mut context = env.context().clone(); // dict(request.env.context)
    // active_id, action, record_id = list(get_action_triples_())[-1]
    let (active_id, action, record_id) = triples
        .last()
        .cloned()
        .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
    let mut action = action.sudo(true);
    if action.get("usage").await?.as_str() == Some("ir_actions_server") && action.get("path").await?.is_truthy() {
        // force read-only evaluation of action_data
        // with action.pool.cursor(readonly=True) as ro_cr:
        //     action_data = action.with_env(action.env(cr=ro_cr, su=False)).run()
        let registry = action.env().registry().clone();
        let ro_cr = registry.cursor(true).await?;
        let ro_env = Environment::new(ro_cr, action.env().uid(), action.env().context().clone(), false, registry)?;
        let run_result = action.with_env(ro_env).call("run", &[], &Object::new()).await;
        let action_data = match run_result {
            Ok(action_data) => ret_value(action_data)?,
            Err(e) if is_read_only_sql_transaction(&e) => {
                // never retry on RO connection, just leave
                return Err(OdooError::access("Unsupported server action"));
            }
            // except ValueError: safe_eval wraps the error into a ValueError (as str)
            Err(e) if !matches!(e, OdooError::Sql(_)) && e.to_string().contains("ReadOnlySqlTransaction") => {
                return Err(OdooError::access("Unsupported server action"));
            }
            Err(e) => return Err(e),
        };
        // transform data into a new record:
        // action = action.env[action_data['type']]
        // action = action.new(action_data, origin=action.browse(action_data.pop('id')))
        let mut action_data = action_data
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("TypeError: run() did not return a dict"))?;
        let id = action_data.shift_remove("id").ok_or_else(|| OdooError::internal("KeyError: 'id'"))?;
        let action_type = action_data
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("KeyError: 'type'"))?
            .to_string();
        let base = action.env().try_model(&action_type)?;
        let origin = base.browse(id.to_i64().unwrap_or_default());
        action = base.new_record(action_data, Some(&origin), None).await?;
    }
    if action.model_name() != "ir.actions.act_window" {
        // e = f"{action._name} are not supported server-side"; raise BadRequest(e)
        return Err(OdooError::user(format!("{} are not supported server-side", action.model_name())));
    }
    // eval_context = dict(action._get_eval_context(action), active_id=active_id,
    //     context=context, allowed_company_ids=request.env.user.company_ids.ids)
    //
    // The Python passes `action` to `_get_eval_context` explicitly; through
    // the port's calling convention the receiver already is the record.
    let base_eval_context = ret_value(action.call("_get_eval_context", &[], &Object::new()).await?)?;
    let mut eval_context = base_eval_context
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal("TypeError: '_get_eval_context' did not return a dict"))?;
    eval_context.insert("active_id".to_string(), active_id);
    eval_context.insert("context".to_string(), Value::Object(context.clone()));
    let company_ids = env.user().recs("company_ids").await?.int_ids()?;
    eval_context.insert("allowed_company_ids".to_string(), Value::from_vec(company_ids));
    // update the context and return
    let action_context = action
        .get("context")
        .await?
        .as_str()
        .ok_or_else(|| OdooError::internal("TypeError: safe_eval() argument must be str"))?
        .to_string();
    let updates = safe_eval(&action_context, Some(&mut eval_context), "eval", None)?;
    let updates = updates
        .as_object()
        .ok_or_else(|| OdooError::internal("TypeError: context.update() expects a mapping"))?
        .clone();
    for (key, value) in updates {
        context.insert(key, value);
    }
    Ok((action, context, eval_context, record_id))
}

/// `psycopg2.errors.ReadOnlySqlTransaction` — SQLSTATE 25006.
fn is_read_only_sql_transaction(e: &OdooError) -> bool {
    matches!(e, OdooError::Sql(sql) if sql.code == "25006")
}

//
// The module-level functions (json.py:247).
//

/// `get_view_id_and_type(action, view_type)` (json.py:247): extract the view
/// id from the action.
pub async fn get_view_id_and_type(action: &Records, view_type: Option<String>) -> OdooResult<(Value, String)> {
    // assert action._name == 'ir.actions.act_window'
    debug_assert_eq!(action.model_name(), "ir.actions.act_window");
    let view_modes: Vec<String> = action
        .get("view_mode")
        .await?
        .as_str()
        .ok_or_else(|| OdooError::internal("'NoneType' object has no attribute 'split'"))?
        .split(',')
        .map(String::from)
        .collect();
    let view_type = match view_type {
        Some(view_type) => view_type,
        None => view_modes
            .first()
            .cloned()
            .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?,
    };

    // view_id = next(view_id for view_id, action_view_type in action.views
    //                if view_type == action_view_type)
    let mut found = false;
    let mut view_id = null;
    if let Some(views) = action.get("views").await?.as_slice() {
        for pair in views {
            if pair.idx(1).and_then(Value::as_str) == Some(view_type.as_str()) {
                view_id = pair.idx(0).cloned().unwrap_or(null);
                found = true;
                break;
            }
        }
    }
    if !found {
        // except StopIteration
        if !view_modes.contains(&view_type) {
            let action_id = action.get("id").await?;
            return Err(OdooError::user(format!(
                "Invalid view type '{view_type}' for action id={action_id}"
            )));
        }
        view_id = Value::Bool(false); // view_id = False
    }
    Ok((view_id, view_type))
}

/// `get_default_domain(model, action, context, eval_context)` (json.py:267).
pub async fn get_default_domain(
    model: &Records,
    action: &Records,
    context: &Object,
    eval_context: &mut Object,
) -> OdooResult<Value> {
    // for ir_filter in model.env['ir.filters'].get_filters(model._name, action._origin.id):
    let filters = ret_value(
        model
            .env()
            .try_model("ir.filters")?
            .call("get_filters", &[Value::from(model.model_name()), origin_id(action)?], &Object::new())
            .await?,
    )?;
    let mut default_domain: Option<Value> = None;
    if let Some(filters) = filters.as_slice() {
        for ir_filter in filters {
            if ir_filter.get("is_default").map(|v| v.is_truthy()).unwrap_or(false) {
                // user filters, static parsing only
                let domain_str = ir_filter
                    .get("domain")
                    .and_then(Value::as_str)
                    .ok_or_else(|| OdooError::internal("KeyError: 'domain'"))?
                    .to_string();
                // domain_str = re.sub(r'\buid\b', str(model.env.uid), domain_str)
                let domain_str = regex_sub_uid(&domain_str, &model.env().uid().to_string());
                default_domain = Some(const_eval(&domain_str)?);
                break;
            }
        }
    }
    match default_domain {
        Some(default_domain) => Ok(default_domain),
        None => {
            // else: def filters_from_context(): ... — the generator is split in
            // two passes so that the XML tree (an sxd document, not Send) never
            // lives across an await point: the first pass validates the filter
            // names and fetches the search view, the second parses it and
            // collects the domains of the matching filters.
            let mut filter_names: Vec<String> = Vec::new();
            for (key, value) in context {
                if key.starts_with("search_default_") && value.is_truthy() {
                    let filter_name = &key[15..];
                    if !check_object_name(filter_name) {
                        // raise ValueError(model.env._("Invalid default search filter name for %s", key))
                        return Err(OdooError::internal(format!("Invalid default search filter name for {key}")));
                    }
                    filter_names.push(filter_name.to_string());
                }
            }
            let mut domains: Vec<String> = Vec::new();
            if !filter_names.is_empty() {
                // view = model.get_view(action.search_view_id.id, 'search')
                let search_view_id = action.get("search_view_id").await?;
                let view = ret_value(
                    model.call("get_view", &[search_view_id, Value::from("search")], &Object::new()).await?,
                )?;
                let arch = view
                    .get("arch")
                    .and_then(Value::as_str)
                    .ok_or_else(|| OdooError::internal("KeyError: 'arch'"))?
                    .to_string();
                let view_tree = XmlTree::parse_str(&arch)?;
                let root = view_tree.root_element().expect("a view arch has a root");
                for filter_name in &filter_names {
                    // if (element := view_tree.find(Rf'.//filter[@name="{filter_name}"]')) is not None:
                    let elements =
                        xpath_elements(root, &format!(r#".//filter[@name="{filter_name}"]"#), &[])?;
                    if let Some(element) = elements.first() {
                        // parse the domain
                        if let Some(domain) = element.get("domain") {
                            domains.push(domain.to_string());
                        }
                        // not parsing context['group_by']
                    }
                }
            }
            // default_domain = Domain.AND(safe_eval(domain, eval_context) for domain in filters_from_context())
            let mut parsed = Vec::with_capacity(domains.len());
            for domain in &domains {
                parsed.push(Domain::new(&safe_eval(domain, Some(eval_context), "eval", None)?)?);
            }
            Ok(Value::from_vec(Domain::and_all(parsed).iter_legacy()))
        }
    }
}

/// `action._origin.id`: the origin id of the (possibly virtual) record,
/// `False` for an empty recordset like Python's `.id`.
fn origin_id(action: &Records) -> OdooResult<Value> {
    match action.ids() {
        [id] => Ok(id.origin().map(Value::Int).unwrap_or(Value::Bool(false))),
        [] => Ok(Value::Bool(false)),
        _ => Err(OdooError::internal(format!("Expected singleton: {}", action.model_name()))),
    }
}

/// `re.sub(r'\buid\b', str(model.env.uid), domain_str)` for the fixed
/// pattern of the Python (the `regex` crate is not a dependency of this
/// unit): replace the standalone `uid` words.
fn regex_sub_uid(domain_str: &str, replacement: &str) -> String {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let chars: Vec<char> = domain_str.chars().collect();
    let mut out = String::with_capacity(domain_str.len());
    let mut index = 0;
    while index < chars.len() {
        let after_index = index + 3;
        if chars[index..].starts_with(&['u', 'i', 'd'])
            && (index == 0 || !is_word(chars[index - 1]))
            && (after_index == chars.len() || !is_word(chars[after_index]))
        {
            out.push_str(replacement);
            index = after_index;
        } else {
            out.push(chars[index]);
            index += 1;
        }
    }
    out
}

/// `date.today()`: the current date in the server's local timezone (the
/// Python `datetime.date.today()`).
fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

/// `get_date_domain(start_date, end_date, view_tree)` (json.py:299).
pub fn get_date_domain(start_date: Option<Value>, end_date: Option<Value>, view_tree: &XmlNode) -> OdooResult<Value> {
    let (start_date, end_date) = if start_date.as_ref().is_some_and(|d| d.is_truthy())
        && end_date.as_ref().is_some_and(|d| d.is_truthy())
    {
        (start_date.expect("checked"), end_date.expect("checked"))
    } else {
        // start_date = date.today() + relativedelta(day=1)
        // end_date = start_date + relativedelta(months=1)
        let start = RelativeDelta { day: Some(1), ..Default::default() }
            .apply_to_date(today())
            .as_date()
            .ok_or_else(|| OdooError::internal("relativedelta(day=1) did not produce a date"))?;
        let end = RelativeDelta::months(1)
            .apply_to_date(start)
            .as_date()
            .ok_or_else(|| OdooError::internal("relativedelta(months=1) did not produce a date"))?;
        (Value::from(start), Value::from(end))
    };
    let date_field = view_tree
        .get("date_start")
        .ok_or_else(|| OdooError::internal("Could not find the date field in the view"))?;
    Ok(v!([v!([date_field, ">=", start_date]), v!([date_field, "<", end_date])]))
}

/// The `isoformat()` of the value of the date-domain triple `index`
/// (`date_domain[index][2].isoformat()` — the port's `Value::Date` string
/// shape is the ISO format, like Python's `date.isoformat()`).
fn triple_date(date_domain: &Value, index: usize) -> OdooResult<String> {
    let triple = date_domain
        .idx(index)
        .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
    let value = triple
        .idx(2)
        .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
    Ok(value.to_string())
}

/// `date.fromisoformat(value)`: an invalid ISO string is a `ValueError` (the
/// caller turns it into a `BadRequest`), a non-string argument is a
/// `TypeError`. The port's `parse_date` also accepts full ISO datetime
/// strings (looser than Python's strict `date.fromisoformat`).
fn iso_date(value: &Value) -> OdooResult<Value> {
    let text = value
        .as_str()
        .ok_or_else(|| OdooError::internal(format!("fromisoformat: argument must be str, not {value:?}")))?;
    odoo::value::parse_date(text)
        .map(Value::from)
        .ok_or_else(|| OdooError::user(format!("Invalid isoformat string: {text:?}")))
}

/// `get_groupby(view_tree, groupby=None, fields=None)` (json.py:309): parse
/// the given groupby and fields and fallback to the view if not provided.
///
/// Return the groupby as a list when given.
/// Otherwise find groupby and fields from the view.
///
/// :param view_tree: The xml tree of the view
/// :param groupby: string or None
/// :param fields: string or None
pub fn get_groupby(
    view_tree: &XmlNode,
    groupby: Option<&str>,
    fields: Option<&str>,
) -> (Option<Vec<Value>>, Option<Vec<Value>>) {
    // if groupby: groupby = groupby.split(',')
    let groupby = groupby.map(|groupby| {
        if groupby.is_empty() {
            // a falsy string behaves like an empty list in the caller
            Vec::new()
        } else {
            groupby.split(',').map(Value::from).collect()
        }
    });
    // if fields: fields = fields.split(',') else: fields = None
    let fields = fields
        .filter(|fields| !fields.is_empty())
        .map(|fields| fields.split(',').map(Value::from).collect::<Vec<_>>());
    if groupby.is_some() {
        return (groupby, fields);
    }

    let root = *view_tree;
    if matches!(root.tag().as_deref(), Some("pivot") | Some("graph")) {
        // extract groupby from the view if we don't have any
        let mut field_by_type: Vec<(String, Vec<Value>)> = Vec::new();
        // findall(r'./field') — the direct <field> children
        for element in root
            .element_children()
            .into_iter()
            .filter(|element| element.tag().as_deref() == Some("field"))
        {
            let name = element.get("name").map(Value::from).unwrap_or(null);
            let key = if matches!(element.get("invisible").unwrap_or(""), "1" | "true") {
                "invisible".to_string()
            } else {
                element.get("type").unwrap_or("normal").to_string()
            };
            // not reading interval from the attribute
            match field_by_type.iter_mut().find(|(existing, _)| *existing == key) {
                Some((_, values)) => values.push(name),
                None => field_by_type.push((key, vec![name])),
            }
        }
        let take = |key: &str| -> Vec<Value> {
            field_by_type
                .iter()
                .find(|(existing, _)| existing == key)
                .map(|(_, values)| values.clone())
                .unwrap_or_default()
        };
        let groupby = [take("row"), take("col"), take("normal")].concat();
        let fields = fields.unwrap_or_else(|| take("measure"));
        return (Some(groupby), Some(fields));
    }
    if let Some(field) = root.get("default_group_by").filter(|field| !field.is_empty()) {
        // in case the kanban view (or other) defines a default grouping
        // return the field name so it is added to the spec
        return (None, Some(vec![Value::from(field)]));
    }
    (None, None)
}

//
// Small stdlib ports used above.
//

/// The `Ret` of a model call as a `Value` (`Ret::None` is Python's `None`).
fn ret_value(ret: Ret) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::Records(_) => Err(OdooError::internal("expected a value, got a recordset")),
        Ret::None => Ok(null),
    }
}

/// `int(value)` (Python): numbers pass through, strings parse
/// (`ValueError` — the caller turns it into a `BadRequest`), other types are
/// a `TypeError`.
fn py_int(value: &Value) -> OdooResult<i64> {
    match value {
        Value::Int(i) => Ok(*i),
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Float(x) => Ok(x.trunc() as i64),
        Value::Str(s) => s
            .trim()
            .parse::<i64>()
            .map_err(|_| OdooError::user(format!("invalid literal for int() with base 10: {s:?}"))),
        _ => Err(OdooError::internal(format!(
            "int() argument must be a string, a bytes-like object or a real number, not {}",
            value.type_name()
        ))),
    }
}

/// `','.join(values)`: a `TypeError` on a non-string element (the Python
/// raises when a name is missing).
fn py_join_comma(values: &[Value]) -> OdooResult<String> {
    let mut out = String::new();
    for (index, value) in values.iter().enumerate() {
        let Some(text) = value.as_str() else {
            return Err(OdooError::internal(format!(
                "TypeError: sequence item {index}: expected str instance, {} found",
                value.type_name()
            )));
        };
        if index > 0 {
            out.push(',');
        }
        out.push_str(text);
    }
    Ok(out)
}

/// `urllib.parse.quote(string, safe='/')` (`quote_from_bytes`): every byte
/// outside the unreserved set (`[A-Za-z0-9_.-~]`) and `safe` is %-escaped,
/// with uppercase hex, over the UTF-8 encoding.
fn url_quote(string: &str, safe: &str) -> String {
    let mut out = String::with_capacity(string.len());
    for byte in string.as_bytes() {
        let c = *byte as char;
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '~') || safe.as_bytes().contains(byte) {
            out.push(c);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `urllib.parse.quote_plus(string, safe='')`: like [`url_quote`] with the
/// space added to `safe`, then every space replaced by `+` (CPython's
/// implementation).
fn url_quote_plus(string: &str, safe: &str) -> String {
    if !string.contains(' ') {
        return url_quote(string, safe);
    }
    url_quote(string, &format!("{safe} ")).replace(' ', "+")
}

/// `urllib.parse.urlencode(query, safe=...)`: `key=value` pairs joined with
/// `&`, both sides quoted with `quote_plus(str(...), safe)` (the values are
/// stringified like Python's `str()`, `None` becoming `'None'`).
fn url_encode(query: &Object, safe: &str) -> String {
    query
        .iter()
        .map(|(key, value)| {
            format!("{}={}", url_quote_plus(key, safe), url_quote_plus(&value.to_string(), safe))
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// The routes of json.py, in file order.
pub fn defs() -> Vec<Route> {
    vec![
        // @http.route('/json/<path:subpath>', auth='user', type='http', readonly=True)
        Route {
            path: "/json/<path:subpath>",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
                Box::pin(async move { web_json(req, args).await })
            }),
        },
        // @http.route('/json/1/<path:subpath>', auth='bearer', bearer_scope='rpc', type='http',
        //             readonly=True)
        Route {
            path: "/json/1/<path:subpath>",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::Bearer,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: [("bearer_scope".to_string(), Value::from("rpc"))].into_iter().collect(),
            handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
                Box::pin(async move { web_json_1(req, args).await })
            }),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `Value::Date` from an ISO string (tests cannot name the chrono type).
    fn date(text: &str) -> Value {
        odoo::value::parse_date(text).map(Value::from).expect("a valid ISO date")
    }

    /// `get_date_domain` with explicit bounds (json.py:299).
    #[test]
    fn date_domain_with_explicit_bounds() {
        let tree = XmlTree::parse_str(r#"<tree date_start="date_deadline"/>"#).unwrap();
        let root = tree.root_element().unwrap();
        let domain = get_date_domain(Some(date("2024-05-01")), Some(date("2024-06-01")), &root).unwrap();
        let expected = v!([
            v!(["date_deadline", ">=", date("2024-05-01")]),
            v!(["date_deadline", "<", date("2024-06-01")]),
        ]);
        assert_eq!(domain, expected);
    }

    /// `get_date_domain` without bounds (json.py:302): the inclusive start
    /// is today + relativedelta(day=1), the exclusive end one month later.
    #[test]
    fn date_domain_defaults_to_the_current_month() {
        let tree = XmlTree::parse_str(r#"<tree date_start="date_deadline"/>"#).unwrap();
        let root = tree.root_element().unwrap();
        let domain = get_date_domain(None, None, &root).unwrap();

        // the same computation, written independently
        use chrono::Datelike as _;
        let start = RelativeDelta { day: Some(1), ..Default::default() }
            .apply_to_date(chrono::Local::now().date_naive())
            .as_date()
            .unwrap();
        let end = RelativeDelta::months(1).apply_to_date(start).as_date().unwrap();
        let expected = v!([
            v!(["date_deadline", ">=", Value::from(start)]),
            v!(["date_deadline", "<", Value::from(end)]),
        ]);
        assert_eq!(domain, expected);

        // invariants: both bounds are the first day of consecutive months
        // (date.today() is the local date, like the Python)
        assert_eq!(start.day(), 1);
        assert_eq!(end.day(), 1);
        let (next_year, next_month) = if start.month() == 12 {
            (start.year() + 1, 1)
        } else {
            (start.year(), start.month() + 1)
        };
        assert_eq!((end.year(), end.month()), (next_year, next_month));
    }

    /// A view without `date_start` raises the Python `ValueError`.
    #[test]
    fn date_domain_needs_a_date_field() {
        let tree = XmlTree::parse_str(r#"<tree/>"#).unwrap();
        let root = tree.root_element().unwrap();
        let error = get_date_domain(Some(date("2024-05-01")), Some(date("2024-06-01")), &root).unwrap_err();
        assert!(error.to_string().contains("Could not find the date field"), "{error}");
    }

    /// `get_groupby` with the query parameters given (json.py:309).
    #[test]
    fn groupby_from_the_query() {
        let tree = XmlTree::parse_str("<kanban/>").unwrap();
        let root = tree.root_element().unwrap();
        let (groupby, fields) = get_groupby(&root, Some("stage_id,user_id"), Some("amount"));
        assert_eq!(
            groupby,
            Some(vec![Value::from("stage_id"), Value::from("user_id")])
        );
        assert_eq!(fields, Some(vec![Value::from("amount")]));
        // a falsy groupby behaves like an empty list for the caller
        let (groupby, fields) = get_groupby(&root, Some(""), Some(""));
        assert_eq!(groupby, Some(Vec::<Value>::new()));
        assert_eq!(fields, None);
    }

    /// `get_groupby` falling back on a pivot view.
    #[test]
    fn groupby_from_a_pivot_view() {
        let tree = XmlTree::parse_str(
            r#"<pivot>
                 <field name="date" interval="month" type="row"/>
                 <field name="user_id" type="col"/>
                 <field name="amount_total" type="measure"/>
                 <field name="name"/>
                 <field name="state" invisible="1"/>
                 <field name="count" type="measure"/>
               </pivot>"#,
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let (groupby, fields) = get_groupby(&root, None, None);
        // row, then col, then the remaining normal fields; the invisible ones
        // are only listed under 'invisible'
        assert_eq!(
            groupby,
            Some(vec![Value::from("date"), Value::from("user_id"), Value::from("name")])
        );
        assert_eq!(fields, Some(vec![Value::from("amount_total"), Value::from("count")]));
    }

    /// `get_groupby` on a kanban view with a default grouping, and on a view
    /// without any grouping information.
    #[test]
    fn groupby_fallbacks() {
        let tree = XmlTree::parse_str(r#"<kanban default_group_by="stage_id"/>"#).unwrap();
        let root = tree.root_element().unwrap();
        let (groupby, fields) = get_groupby(&root, None, None);
        assert_eq!(groupby, None);
        assert_eq!(fields, Some(vec![Value::from("stage_id")]));

        let tree = XmlTree::parse_str(r#"<kanban default_group_by=""/>"#).unwrap();
        let root = tree.root_element().unwrap();
        let (groupby, fields) = get_groupby(&root, None, None);
        // `if view_tree.attrib.get('default_group_by'):` — an empty attribute
        // is falsy: the branch is skipped entirely
        assert_eq!(groupby, None);
        assert_eq!(fields, None);

        let tree = XmlTree::parse_str(r#"<list/>"#).unwrap();
        let root = tree.root_element().unwrap();
        let (groupby, fields) = get_groupby(&root, None, None);
        assert_eq!(groupby, None);
        assert_eq!(fields, None);
    }

    /// `get_groupby` keeps the missing field names as `None` (the Python
    /// appends them and `','.join` would raise a `TypeError`).
    #[test]
    fn groupby_keeps_missing_names() {
        let tree = XmlTree::parse_str(r#"<graph><field/></graph>"#).unwrap();
        let root = tree.root_element().unwrap();
        let (groupby, fields) = get_groupby(&root, None, None);
        assert_eq!(groupby, Some(vec![null]));
        assert_eq!(fields, Some(Vec::<Value>::new()));
        // ','.join(groupby) — a TypeError, like the Python
        let error = py_join_comma(&groupby.unwrap()).unwrap_err();
        assert!(error.to_string().contains("expected str instance"), "{error}");
    }

    /// `re.sub(r'\buid\b', ...)`.
    #[test]
    fn uid_word_substitution() {
        assert_eq!(regex_sub_uid("{'uid': 1, 'x': uid}", "5"), "{'5': 1, 'x': 5}");
        // \b: a uid inside a longer word is kept
        assert_eq!(regex_sub_uid("xuid uidx uid_x", "5"), "xuid uidx uid_x");
        assert_eq!(regex_sub_uid("(uid)", "42"), "(42)");
        assert_eq!(regex_sub_uid("", "5"), "");
    }

    /// `py_int`, the port of Python's `int()`.
    #[test]
    fn int_conversions() {
        assert_eq!(py_int(&Value::Int(7)).unwrap(), 7);
        assert_eq!(py_int(&Value::Bool(true)).unwrap(), 1);
        assert_eq!(py_int(&Value::Float(3.9)).unwrap(), 3);
        assert_eq!(py_int(&Value::from(" 10 ")).unwrap(), 10);
        // ValueError → the BadRequest of the caller (a user error here)
        let error = py_int(&Value::from("10.5")).unwrap_err();
        assert!(error.to_string().contains("invalid literal for int()"), "{error}");
        // TypeError on other types
        assert!(py_int(&null).is_err());
    }

    /// `url_quote` / `url_quote_plus` / `url_encode`, checked against the
    /// stdlib (probed with Python 3.12).
    #[test]
    fn url_encoding_matches_the_stdlib() {
        assert_eq!(url_quote_plus("a b+c", ""), "a+b%2Bc");
        assert_eq!(url_quote_plus("a/b+c", "/"), "a/b%2Bc");
        assert_eq!(url_quote_plus("()[] '", "()[] '"), "()[]+'");
        assert_eq!(url_quote_plus("e", "()[] '"), "e");
        assert_eq!(url_quote_plus("a+b", "+"), "a+b");
        assert_eq!(url_quote("a+b", "+"), "a+b");
        // non-ASCII: %-escaped over the UTF-8 bytes
        assert_eq!(url_quote_plus("é", ""), "%C3%A9");
        // urlencode
        let mut query = Object::new();
        query.insert("view_type".into(), Value::from("list"));
        query.insert("domain".into(), Value::from("[(1,2)]"));
        assert_eq!(url_encode(&query, ""), "view_type=list&domain=%5B%281%2C2%29%5D");
        let mut query = Object::new();
        query.insert("d".into(), Value::from("[1,2]"));
        query.insert("s".into(), Value::from("a b"));
        assert_eq!(url_encode(&query, "()[], '"), "d=[1,2]&s=a+b");
        // values are stringified like Python's str()
        let mut query = Object::new();
        query.insert("k1".into(), Value::from("v1"));
        query.insert("k2".into(), null);
        assert_eq!(url_encode(&query, ""), "k1=v1&k2=None");
    }
}
