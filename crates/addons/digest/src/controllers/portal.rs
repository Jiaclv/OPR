//! Port of `odoo/addons/digest/controllers/portal.py` (unit digest-ctl-portal):
//! `class DigestController(Controller)` and its three routes.
//!
//! Per docs/HTTP_DESIGN.md §3 every `@route` becomes a handler function plus a
//! `Route` entry; the model calls go through `req.env()?.model(...)`
//! dynamically. The core of the two unsubscribe routes and of
//! `set_periodicity` is factored into `unsubscribe_core` / `set_periodicity_core`,
//! so the pure control flow is testable without an HTTP request (the handlers
//! only bind the route arguments and build the response).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{Auth, BoxedHandler, Readonly, Route, RouteArgs, RouteType};

/// The default description of a werkzeug `Forbidden` (HTTP 403):
/// `raise Forbidden()` with no message.
const FORBIDDEN: &str = "403 Forbidden: You don't have the permission to access the requested resource. It is either read-protected or not accessible to the server.";

/// `int(value)` on a decimal string (`ValueError` → internal error, like the
/// Python `int()` in a handler).
fn py_int(value: &Value) -> OdooResult<i64> {
    value
        .to_i64()
        .ok_or_else(|| OdooError::internal(format!("invalid literal for int() with base 10: {}", value.py_repr())))
}

/// `if one_click and int(one_click) and request.httprequest.method != "POST"`:
/// whether the request must be rejected with a `Forbidden` (portal.py:41).
fn one_click_is_forbidden(one_click: Option<&str>, method_is_post: bool) -> OdooResult<bool> {
    let Some(one_click) = one_click else {
        return Ok(false);
    };
    let one_click = Value::from(one_click);
    // `one_click and int(one_click)` — a falsy string or a zero value passes
    if !one_click.is_truthy() {
        return Ok(false);
    }
    if py_int(&one_click)? == 0 {
        return Ok(false);
    }
    Ok(!method_is_post)
}

/// The ids of a recordset as the `Value` a render context carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
fn ids_value(recs: &Records) -> Value {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(id.to_value());
    }
    if ids.is_empty() {
        return Value::Bool(false);
    }
    Value::from_vec(ids)
}

/// `DigestController.digest_unsubscribe_oneclick` (portal.py:16): Propose a
/// one click button to the user to unsubscribe as defined in rfc8058.
///
/// Only POST method is allowed preventing the risk that anti-spam trigger
/// unwanted unsubscribe (scenario explained in the same rfc). Note: this
/// method must support encoding method 'multipart/form-data' and
/// 'application/x-www-form-urlencoded'.
///
/// csrf is disabled on this route because it will be called by the MUA with
/// unpredictable session at that time.
async fn digest_unsubscribe_oneclick(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let digest_id = args.path.int("digest_id")?;
    let token = args.kwargs.opt_str("token")?.map(str::to_string);
    let user_id = args.kwargs.opt_str("user_id")?.map(str::to_string);
    // self.digest_unsubscribe(digest_id, token=token, user_id=user_id) — no
    // `one_click`: the MUA one-click POST never carries the deprecated flag.
    unsubscribe_core(req.env()?, digest_id, token, user_id, None, req.method().as_str() == "POST").await?;
    // Response(status=200): an empty body with the default status.
    let mut response = Response::new(ResponseBody::Empty);
    response.set_status(200);
    Ok(response)
}

/// `DigestController.digest_unsubscribe` (portal.py:26): Unsubscribe a given
/// user from a given digest.
///
/// :param int digest_id: id of digest to unsubscribe from
/// :param str token: token preventing URL forgery
/// :param user_id: id of user to unsubscribe
/// :param int one_click: set it to 1 when using the URL in the header of
///   the email to allow mail user agent to propose a one click button to the
///   user to unsubscribe as defined in rfc8058. When set to True, only POST
///   method is allowed preventing the risk that anti-spam trigger unwanted
///   unsubscribe (scenario explained in the same rfc). Note: this method
///   must support encoding method 'multipart/form-data' and
///   'application/x-www-form-urlencoded'. NOTE: DEPRECATED PARAMETER
async fn digest_unsubscribe(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let digest_id = args.path.int("digest_id")?;
    let token = args.kwargs.opt_str("token")?.map(str::to_string);
    let user_id = args.kwargs.opt_str("user_id")?.map(str::to_string);
    let one_click = args.kwargs.opt_str("one_click")?.map(str::to_string);
    // request.render('digest.portal_digest_unsubscribed', {'digest': digest_sudo})
    let digest_sudo =
        unsubscribe_core(req.env()?, digest_id, token, user_id, one_click, req.method().as_str() == "POST")
            .await?;
    let mut qcontext = Object::new();
    qcontext.insert("digest".to_string(), ids_value(&digest_sudo));
    // `req.render(template, qcontext, lazy=true)` — the lazy branch of
    // `Request::render`, inlined because the shim's `render` future is not
    // `Send` (its non-lazy branch borrows the non-Sync `Response`; see the
    // status file: INTEGRATION: call `req.render(..)` once it is `Send`).
    let mut response = Response::new(ResponseBody::Empty);
    response.set_default(Some("digest.portal_digest_unsubscribed"), Some(qcontext), None);
    Ok(response)
}

/// The body of `digest_unsubscribe` (portal.py:41-60), without the response
/// rendering; returns the sudo digest the unsubscribe ran on.
async fn unsubscribe_core(
    env: Environment,
    digest_id: i64,
    token: Option<String>,
    user_id: Option<String>,
    one_click: Option<String>,
    method_is_post: bool,
) -> OdooResult<Records> {
    if one_click_is_forbidden(one_click.as_deref(), method_is_post)? {
        return Err(OdooError::access(FORBIDDEN));
    }

    let digest_sudo = env.model("digest.digest").sudo(true).browse(digest_id).exists().await?;
    // Python truthiness: a token/user_id only counts when it is non-empty.
    let has_token = token.as_deref().is_some_and(|token| !token.is_empty());
    let has_user_id = user_id.as_deref().is_some_and(|user_id| !user_id.is_empty());

    // new route parameters
    if !digest_sudo.is_empty() && has_token && has_user_id {
        let token = token.expect("checked above");
        let user_id = user_id.expect("checked above");
        let user_id = py_int(&Value::from(user_id.as_str()))?;
        let correct_token = ret_value(
            digest_sudo
                .call("_get_unsubscribe_token", &[Value::from(user_id)], &Object::new())
                .await?,
            "_get_unsubscribe_token",
        )?
        .to_string();
        // tools.consteq(correct_token, token)
        if !odoo_tools::misc::consteq_str(&correct_token, &token) {
            return Err(OdooError::missing(
                "404 Not Found: The requested URL was not found on the server. \
                 If you entered the URL manually please check your spelling and try again.",
            ));
        }
        // digest_sudo._action_unsubscribe_users(request.env['res.users'].sudo().browse(int(user_id)))
        digest_sudo
            .call(
                "_action_unsubscribe_users",
                &[Value::from_vec([Value::Int(user_id)])],
                &Object::new(),
            )
            .await?;
    }
    // old route was given without any token or user_id but only for auth users
    else if !digest_sudo.is_empty()
        && !has_token
        && !has_user_id
        && !env.user().get("share").await?.is_truthy()
    {
        digest_sudo.call("action_unsubscribe", &[], &Object::new()).await?;
    } else {
        // raise NotFound()
        return Err(OdooError::missing(
            "404 Not Found: The requested URL was not found on the server. \
             If you entered the URL manually please check your spelling and try again.",
        ));
    }
    Ok(digest_sudo)
}

/// `DigestController.digest_set_periodicity` (portal.py:63).
async fn digest_set_periodicity(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let digest_id = args.path.int("digest_id")?;
    // periodicity='weekly': the default of the handler signature
    let periodicity = args
        .kwargs
        .opt_str("periodicity")?
        .unwrap_or("weekly")
        .to_string();
    let digest = set_periodicity_core(req.env()?, digest_id, &periodicity).await?;
    // url = f"/odoo/{digest._name}/{digest.id}" — `digest.id` of an empty
    // recordset is `None` in Python ("None" in the f-string).
    let digest_id_value = digest.ids().first().map(Id::to_value).unwrap_or(Value::Null);
    let url = format!("/odoo/digest.digest/{}", digest_id_value.to_string());
    req.redirect(&url, 303, true).await
}

/// The body of `digest_set_periodicity` (portal.py:64-70) without the
/// redirect; returns the (possibly empty) sudo digest.
async fn set_periodicity_core(env: Environment, digest_id: i64, periodicity: &str) -> OdooResult<Records> {
    // if not request.env.user.has_group('base.group_erp_manager'): raise Forbidden()
    let has_group = ret_value(
        env.user()
            .call("has_group", &[v!("base.group_erp_manager")], &Object::new())
            .await?,
        "res.users.has_group",
    )?;
    if !has_group.is_truthy() {
        return Err(OdooError::access(FORBIDDEN));
    }
    if !matches!(periodicity, "daily" | "weekly" | "monthly" | "quarterly") {
        // raise ValueError(_('Invalid periodicity set on digest'))
        return Err(OdooError::internal("Invalid periodicity set on digest"));
    }

    let digest = env.model("digest.digest").browse(digest_id).exists().await?;
    digest
        .call("action_set_periodicity", &[Value::from(periodicity)], &Object::new())
        .await?;
    Ok(digest)
}

/// The `Value` a dynamic call returned, when it must carry one.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The routes of the file, in the order of the Python decorators.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.push(Route {
        // @route('/digest/<int:digest_id>/unsubscribe_oneclik', type='http', website=True,
        //        auth='public', methods=['POST'], csrf=False) — csrf is disabled
        // here because it will be called by the MUA with unpredictable session
        // at that time
        path: "/digest/<int:digest_id>/unsubscribe_oneclik",
        methods: &["POST"],
        type_: RouteType::Http,
        auth: Auth::Public,
        csrf: Some(false),
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: [("website".to_string(), v!(true))].into_iter().collect(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { digest_unsubscribe_oneclick(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/digest/<int:digest_id>/unsubscribe', type='http', website=True,
        //        auth='public', methods=['GET', 'POST'])
        path: "/digest/<int:digest_id>/unsubscribe",
        methods: &["GET", "POST"],
        type_: RouteType::Http,
        auth: Auth::Public,
        // not set on the decorator: the per-type default (enforced for 'http')
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: [("website".to_string(), v!(true))].into_iter().collect(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { digest_unsubscribe(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/digest/<int:digest_id>/set_periodicity', type='http', website=True,
        //        auth='user')
        path: "/digest/<int:digest_id>/set_periodicity",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: [("website".to_string(), v!(true))].into_iter().collect(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { digest_set_periodicity(req, args).await })
        }),
    });
    routes
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
