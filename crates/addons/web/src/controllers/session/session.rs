//! Port of `odoo/addons/web/controllers/session.py` (unit web-ctl-session).
//!
//! The `Session` controller: the JSON-RPC entry points of the client session
//! (`get_session_info`, `authenticate`, `modules`, `check`, `account`,
//! `destroy`) and the HTTP ones (`logout`, `identity`, `identity/check`,
//! `fingerprint/check`).
//!
//! The session functions (`authenticate`, `logout`, `save_session`, `touch`,
//! `update_device_fingerprint`) live in `odoo_http::session` (unit
//! http-session); the model calls go through `req.env()?.model(...).call(..)`.

use odoo::init::SUPERUSER_ID;
use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_orm::environments::Environment;

use super::{jsonrpc_result, required_string, ret_value};

/// `Session.get_session_info` — `/web/session/get_session_info`
/// (`type='jsonrpc'`, `auth='user'`, `readonly=True`).
async fn get_session_info(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    // Crapy workaround for unupdatable Odoo Mobile App iOS (Thanks Apple :@)
    let mut session = req.session();
    odoo_http::session::touch(&mut session);
    req.set_session(session);

    let env = req.env()?;
    let session_info = ret_value(
        env.model("ir.http").call("session_info", &[], &Object::new()).await?,
    )?;
    jsonrpc_result(req, &session_info)
}

/// `Session.authenticate(db, login, password, base_location=None)` —
/// `/web/session/authenticate` (`type='jsonrpc'`, `auth="none"`,
/// `readonly=False`).
async fn authenticate(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = &args.kwargs;
    let db = required_string(params, "db", "authenticate")?;
    let login = required_string(params, "login", "authenticate")?;
    let password = required_string(params, "password", "authenticate")?;
    // accepted but unused by the Python method
    let _base_location = params.get("base_location");

    // `if not db_filter([db]): raise AccessError("Database not found.")`
    if super::utils::db_filter(&[db.clone()], None).await?.is_empty() {
        let e = "Database not found.";
        return Err(OdooError::access(e)); // pylint: disable=missing-gettext
    }

    // `with ExitStack() as stack:` — the Python cursor of the temporary
    // environment is closed (rolled back) when the block exits; the port's
    // cursor is dropped the same way.
    let env: Environment = if !req.db().is_some_and(|request_db| request_db == db) {
        // Use a new env only when no db on the request, which means the env was not set on in through `serve_db`
        // or the db is different than the request db
        let registry = odoo_orm::registry::Registry::get_or_new(&db)?;
        let cr = registry.cursor(false).await?;
        // Python: `odoo.api.Environment(cr, None, {})` — the port's
        // environments need an integer uid, the stand-in is `SUPERUSER_ID`
        // (the model-level calls of `authenticate` / `session_info` override
        // the user explicitly; see the status file, Deviations).
        Environment::new(cr, SUPERUSER_ID, Object::new(), false, registry.clone())?
    } else {
        req.env()?
    };

    let credential = vals! {
        "login": login,
        "password": password,
        "type": "password",
    };
    let mut session = req.session();
    let auth_info = odoo_http::session::authenticate(&mut session, &env, &credential).await?;
    req.set_session(session.clone());
    // `if auth_info['uid'] != request.session.uid:` — the MFA partial session
    // case (the session uid stays `None` while `auth_info['uid']` is set).
    let auth_uid = auth_info.get("uid").cloned().unwrap_or(null);
    if !auth_uid.py_eq(&session.uid()) {
        // Crapy workaround for unupdatable Odoo Mobile App iOS (Thanks Apple :@) and Android
        // Correct behavior should be to raise AccessError("Renewing an expired session for user that has multi-factor-authentication is not supported. Please use /web/login instead.")
        return jsonrpc_result(req, &v!({"uid": null}));
    }

    session.set_db(db);
    req.set_session(session.clone());
    odoo_http::session::save_session(req, Some(&env)).await?;

    // `env['ir.http'].with_user(request.session.uid).session_info()` —
    // `with_user(None)` keeps the environment.
    let mut ir_http = env.model("ir.http");
    if let Some(uid) = session.uid_opt() {
        ir_http = ir_http.with_env(env.derived(Some(uid), None, None)?);
    }
    let session_info = ret_value(
        ir_http.call("session_info", &[], &Object::new()).await?,
    )?;
    jsonrpc_result(req, &session_info)
}

/// `Session.modules` — `/web/session/modules` (`type='jsonrpc'`,
/// `auth='user'`, `readonly=True`).
async fn modules(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    // return all installed modules. Web client is smart enough to not load a module twice
    let init_modules = req.env()?.registry().init_modules.clone();
    // Python `list(set)` iterates the set in an arbitrary order; the port's
    // `BTreeSet` iterates sorted (see the status file, Deviations).
    let module_names: Vec<Value> = init_modules.iter().map(Value::from).collect();
    jsonrpc_result(req, &Value::from_vec(module_names))
}

/// `Session.check` — `/web/session/check` (`type='jsonrpc'`, `auth='user'`,
/// `readonly=True`).
async fn check(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    // return  # ir.http@_authenticate does the job
    let _ = req;
    jsonrpc_result(req, &null)
}

/// `Session.account` — `/web/session/account` (`type='jsonrpc'`,
/// `auth='user'`, `readonly=True`).
async fn account(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let icp = env.model("ir.config_parameter").sudo(true);
    let database_uuid = ret_value(
        icp.call("get_str", &[Value::from("database.uuid")], &Object::new()).await?,
    )?;
    let base_url = ret_value(
        icp.call("get_str", &[Value::from("web.base.url")], &Object::new()).await?,
    )?;
    // `json.dumps({'d': request.db, 'u': ICP.get_str('web.base.url')})`
    let state = odoo_http::requestlib::json_dumps(&v!({
        "d": req.db().map(Value::from).unwrap_or(null),
        "u": base_url,
    }));
    let params = vals! {
        "response_type": "token",
        "client_id": database_uuid,
        "state": state,
        "scope": "userinfo",
    };
    let url = format!("https://accounts.odoo.com/oauth2/auth?{}", odoo_http::requestlib::url_encode(&params));
    jsonrpc_result(req, &Value::from(url))
}

/// `Session.destroy` — `/web/session/destroy` (`type='jsonrpc'`,
/// `auth='user'`, `readonly=True`).
async fn destroy(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let mut session = req.session();
    odoo_http::session::logout(&mut session, false).await?;
    req.set_session(session);
    jsonrpc_result(req, &null)
}

/// `Session.logout(redirect='/odoo')` — `/web/session/logout`
/// (`type='http'`, `auth='none'`, `methods=['POST']`, `readonly=True`).
async fn logout(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let redirect = args
        .kwargs
        .get("redirect")
        .map(Value::to_string)
        .unwrap_or_else(|| "/odoo".to_string());
    let mut session = req.session();
    odoo_http::session::logout(&mut session, true).await?;
    req.set_session(session);
    req.redirect(&redirect, 303, true).await
}

/// `Session.session_identity(redirect=None)` — `/web/session/identity`
/// (`type='http'`, `auth='user'`, `methods=['GET']`, `sitemap=False`,
/// `check_identity=False`).
///
/// Display the authentication form in a page. Used when an HTTP call raises a `CheckIdentityException`.
async fn session_identity(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let redirect = args.kwargs.get("redirect").cloned().unwrap_or(null);
    super::render_template(req, "web.check_identity", Some(vals! {"redirect": redirect}).into()).await
}

/// `Session.session_identity_check(**kwargs)` — `/web/session/identity/check`
/// (`type='jsonrpc'`, `auth='user'`, `methods=['POST']`,
/// `check_identity=False`).
///
/// JSON route used to receive the authentication form sent by the user.
async fn session_identity_check(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let result = ret_value(
        env.model("ir.http")
            .call("_check_identity", &[Value::Object(args.kwargs.clone())], &Object::new())
            .await?,
    )?;
    jsonrpc_result(req, &result)
}

/// `Session.session_fingerprint_check(fingerprint)` —
/// `/web/session/fingerprint/check` (`type='http'`, `auth='user'`,
/// `methods=['POST']`, `check_identity=False`, `csrf=False`).
///
/// HTTP route used to receive the fingerprint of the current device.
async fn session_fingerprint_check(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let fingerprint = required_string(&args.kwargs, "fingerprint", "session_fingerprint_check")?;
    let mut session = req.session();
    let trusted = odoo_http::session::update_device_fingerprint(&mut session, req, &fingerprint)?;
    req.set_session(session);
    if !trusted {
        // `raise Forbidden("Invalid fingerprint")` — HTTP 403
        let e = "Invalid fingerprint";
        return Err(OdooError::access(e));
    }
    // `Response(status=HTTPStatus.NO_CONTENT)`
    Ok(Response::with(ResponseBody::Empty, 204, Default::default()))
}

/// The routes of `session.py`, in declaration order (each path of the Python
/// decorator is one route here).
pub fn defs() -> Vec<Route> {
    vec![
        // @route('/web/session/get_session_info', type='jsonrpc', auth='user', readonly=True)
        Route {
            path: "/web/session/get_session_info",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(get_session_info),
        },
        // @route('/web/session/authenticate', type='jsonrpc', auth="none", readonly=False)
        Route {
            path: "/web/session/authenticate",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(authenticate),
        },
        // @route('/web/session/modules', type='jsonrpc', auth='user', readonly=True)
        Route {
            path: "/web/session/modules",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(modules),
        },
        // @route('/web/session/check', type='jsonrpc', auth='user', readonly=True)
        Route {
            path: "/web/session/check",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(check),
        },
        // @route('/web/session/account', type='jsonrpc', auth='user', readonly=True)
        Route {
            path: "/web/session/account",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(account),
        },
        // @route('/web/session/destroy', type='jsonrpc', auth='user', readonly=True)
        Route {
            path: "/web/session/destroy",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(destroy),
        },
        // @route('/web/session/logout', type='http', auth='none', methods=['POST'], readonly=True)
        Route {
            path: "/web/session/logout",
            methods: &["POST"],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(logout),
        },
        // @route('/web/session/identity', type='http', auth='user', methods=['GET'], sitemap=False, check_identity=False)
        Route {
            path: "/web/session/identity",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"sitemap": false, "check_identity": false},
            handler: http_handler!(session_identity),
        },
        // Cannot be readonly because checking the identity can lead to some data being written
        // (e.g. totp rate limit during a totp by mail)
        // @route('/web/session/identity/check', type='jsonrpc', auth='user', methods=['POST'], check_identity=False)
        Route {
            path: "/web/session/identity/check",
            methods: &["POST"],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"check_identity": false},
            handler: http_handler!(session_identity_check),
        },
        // @route('/web/session/fingerprint/check', type='http', auth='user', methods=['POST'], check_identity=False, csrf=False)
        Route {
            path: "/web/session/fingerprint/check",
            methods: &["POST"],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: Some(false),
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"check_identity": false},
            handler: http_handler!(session_fingerprint_check),
        },
    ]
}
