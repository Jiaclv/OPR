//! Port of `odoo/addons/web/controllers/home.py` (unit web-ctl-session).
//!
//! The `Home` controller: the web client bootstrap (`/web`, `/odoo`, ...),
//! the login flows, `load_menus`, the admin switch, the cloc report, the
//! health check and `robots.txt`.
//!
//! The QWeb renders (`web.webclient_bootstrap`, `web.login`,
//! `web.login_successful`, `web.check_identity`) go through the
//! `render_template` helper of the aggregator: the eager render of
//! `ir.ui.view._render_template` (the pipeline Python's lazy response runs in
//! `flatten()`), while the routes, the parameter handling and the redirects
//! are ported in full.

use odoo::init::SUPERUSER_ID;
use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};

use super::{
    jsonrpc_result, make_json_response_with_headers, make_response_with_headers, render_template,
    ret_object, ret_value,
};
use super::utils::{base_url, db_list, ensure_db, full_url, is_user_internal, og_title_from_path};

// Shared parameters for all login/signup flows
const SIGN_UP_REQUEST_PARAMS: &[&str] = &[
    "db",
    "login",
    "debug",
    "token",
    "message",
    "error",
    "scope",
    "mode",
    "redirect",
    "redirect_hostname",
    "email",
    "name",
    "partner_id",
    "password",
    "confirm_password",
    "city",
    "country_id",
    "lang",
    "signup_email",
];
const LOGIN_SUCCESSFUL_PARAMS: &[&str] = &[];
const CREDENTIAL_PARAMS: &[&str] = &["login", "password", "type"];

/// Set a header on the response (`response.headers[name] = value`). The port
/// has no `http` crate dependency, so the `HeaderValue` type stays inferred.
fn set_header(response: &mut Response, name: &'static str, value: &str) -> OdooResult<()> {
    let parsed = value
        .parse()
        .map_err(|e| OdooError::internal(format!("invalid header {name}: {e}")))?;
    response.headers_mut().insert(name, parsed);
    Ok(())
}

/// The `secret is None` branch of `odoo.tools.misc.hmac` (misc.py:1811): read
/// `database.secret` from the config parameters of the environment (the
/// odoo-tools `hmac` takes the secret as a parameter because its crate sits
/// below the ORM).
async fn misc_hmac_secret(env: &odoo_orm::environments::Environment) -> OdooResult<Vec<u8>> {
    let secret = ret_value(
        env.model("ir.config_parameter")
            .sudo(true)
            .call("get_param", &[Value::from("database.secret")], &Object::new())
            .await?,
    )?;
    Ok(secret.to_string().into_bytes())
}

/// `Home.index(s_action=None, db=None, **kw)` — `/` (`type='http'`,
/// `auth="none"`).
async fn index(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let session_uid = req.session().uid();
    if req.db().is_some_and(|db| !db.is_empty()) && session_uid.is_truthy() {
        let uid = session_uid.to_i64().unwrap_or_default();
        if !is_user_internal(uid).await? {
            let query = req.params().unwrap_or_default();
            return req.redirect_query("/web/login_successful", Some(&query), 303, true).await;
        }
    }
    let query = req.params().unwrap_or_default();
    req.redirect_query("/odoo", Some(&query), 303, true).await
}

/// `Home._web_client_readonly(rule, args)`: the callable of
/// `readonly=_web_client_readonly` — the web client route is never readonly.
fn web_client_readonly(_rule: &Route, _args: &RouteArgs) -> bool {
    false
}

/// `Home.web_client(s_action=None, **kw)` — `/web`, `/odoo`,
/// `/odoo/<path:subpath>`, `/scoped_app/<path:subpath>` (`type='http'`,
/// `auth="none"`, `readonly=_web_client_readonly`).
///
/// Ideally, this route should be `auth="user"` but that don't work in non-monodb mode.
async fn web_client(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let request = req;
    let kw = &args.kwargs;

    // Ensure we have both a database and a user
    if let Some(response) = ensure_db(None, None).await? {
        return Ok(response);
    }
    if !request.session().uid().is_truthy() {
        let mut query = Object::new();
        query.insert("redirect".into(), Value::from(request.httprequest().full_path()));
        return request.redirect_query("/web/login", Some(&query), 303, true).await;
    }
    if let Some(redirect) = kw.get("redirect").filter(|value| value.is_truthy()) {
        return request.redirect(&redirect.to_string(), 303, true).await;
    }
    let mut session = request.session();
    odoo_http::session::check(&mut session, odoo_http::session::RequestOrEnv::Request(request)).await?;
    request.set_session(session.clone());
    if !is_user_internal(request.session().uid_opt().unwrap_or_default()).await? {
        return request.redirect("/web/login_successful", 303, true).await;
    }

    // Side-effect, refresh the session lifetime
    let mut session = request.session();
    odoo_http::session::touch(&mut session);
    request.set_session(session.clone());

    // Restore the user on the environment, it was lost due to auth="none"
    request.update_env(session.uid_opt(), None, None)?;
    let rendered: OdooResult<Response> = async {
        let env = request.env()?;
        if !env.user().is_empty() {
            env.user().call("_on_webclient_bootstrap", &[], &Object::new()).await?;
        }
        let mut context = ret_object(
            env.model("ir.http").call("webclient_rendering_context", &[], &Object::new()).await?,
            "ir.http.webclient_rendering_context",
        )?;

        // Add the browser_cache_secret here and not in session_info() so it is only returned
        // by pages with cache-control: "no-store" (see below)
        // Reuse session security related fields, to change the key when a security event
        // occurs for the user, like a password or 2FA change.
        let hmac_payload = ret_value(
            env.user().call("_session_token_get_values", &[], &Object::new()).await?,
        )?; // already ordered
            // `hmac(request.env(su=True), "browser_cache_key", hmac_payload)`
        let su_env = env.derived(None, None, Some(true))?;
        let secret = misc_hmac_secret(&su_env).await?;
        let secret = odoo_tools::misc::hmac(
            "browser_cache_key",
            &hmac_payload,
            &secret,
            odoo_tools::misc::HashFunction::Sha256,
        )?;
        let session_info = context
            .get_mut("session_info")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| OdooError::internal("KeyError: 'session_info'"))?;
        session_info.insert("browser_cache_secret".into(), Value::from(secret));

        let mut response = render_template(request, "web.webclient_bootstrap", Some(context)).await?;
        set_header(&mut response, "X-Frame-Options", "DENY")?;
        set_header(&mut response, "Cache-Control", "no-store")?;
        Ok(response)
    }
    .await;
    match rendered {
        Ok(response) => Ok(response),
        // except AccessError: return request.redirect('/web/login?error=access')
        Err(OdooError::AccessError(_)) => request.redirect("/web/login?error=access", 303, true).await,
        Err(e) => Err(e),
    }
}

/// `Home.web_load_menus(lang=None)` — `/web/webclient/load_menus`
/// (`type='http'`, `auth='user'`, `methods=['GET']`, `readonly=True`,
/// `check_identity=False`).
///
/// `/web/webclient/load_menus` must be `check_identity=False`
/// because it is called in Javascript using a simple `fetch` rather than a `rpc(...)`
/// within a QWeb template (see `web.webclient_bootstrap` in `webclient_templates.xml`).
/// Only `rpc` is overriden to catch `CheckIdentityException` to display the screen lock dialog.
/// `fetch` isn't and therefore raises an error upon receiving a `CheckIdentityException`.
///
/// Loads the menus for the webclient
/// :param lang: language in which the menus should be loaded (only works if language is installed)
/// :return: the menus (including the images in Base64)
async fn web_load_menus(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let lang = args.kwargs.get("lang").cloned().unwrap_or(null);
    if lang.is_truthy() {
        req.update_context(vals! {"lang": lang})?;
    }

    let env = req.env()?;
    let debug = req.session().debug();
    let menus = ret_value(
        env.model("ir.ui.menu").call("load_web_menus", &[debug], &Object::new()).await?,
    )?;
    make_json_response_with_headers(req, &menus, &[("Cache-Control", "no-store")]).await
}

/// `Home._login_redirect(uid, redirect=None)`.
async fn _login_redirect(uid: i64, redirect: Option<&str>) -> OdooResult<String> {
    super::utils::_get_login_redirect_url(uid, redirect).await
}

/// `Home.web_login(redirect=None, **kw)` — `/web/login` (`type='http'`,
/// `auth='none'`, `readonly=False`,
/// `list_as_website_content=_lt("Login")`).
async fn web_login(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let request = req;
    let redirect = args.kwargs.get("redirect").and_then(Value::as_str).map(str::to_string);

    ensure_db(None, None).await?;
    let mut params = request.params().unwrap_or_default();
    params.insert("login_success".into(), Value::Bool(false));
    request.set_params(params.clone());
    if request.method().as_str() == "GET" && redirect.is_some() && request.session().uid().is_truthy() {
        return request.redirect(redirect.as_deref().unwrap_or_default(), 303, true).await;
    }

    // simulate hybrid auth=user/auth=public, despite using auth=none to be able
    // to redirect users when no db is selected - cfr ensure_db()
    let env = request.env()?;
    // `if request.env.uid is None:` — the env of an auth='none' route is built
    // from the session, so its uid is "no user" exactly when the session has
    // none (see the status file, Deviations).
    if request.session().uid().is_null() {
        // no user -> auth=public with specific website public user
        env.model("ir.http").call("_auth_method_public", &[v!({})], &Object::new()).await?;
    } else {
        // auth=user
        request.update_env(request.session().uid_opt(), None, None)?;
    }

    let mut values: Object = params
        .iter()
        .filter(|(key, _)| SIGN_UP_REQUEST_PARAMS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    // try: values['databases'] = db_list() except AccessDenied: values['databases'] = None
    let databases: OdooResult<Vec<String>> = db_list(false, None).await;
    values.insert(
        "databases".into(),
        match databases {
            Ok(databases) => Value::from_vec(databases.into_iter().map(Value::from).collect::<Vec<_>>()),
            Err(e) if matches!(e, OdooError::AccessDenied(_)) => null,
            Err(e) => return Err(e),
        },
    );

    if request.method().as_str() == "POST" {
        // try: ... except AccessDenied as e: ...
        let login_attempt: OdooResult<Response> = async {
            let mut credential: Object = params
                .iter()
                .filter(|(key, value)| CREDENTIAL_PARAMS.contains(&key.as_str()) && value.is_truthy())
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            credential
                .entry("type".to_string())
                .or_insert_with(|| Value::from("password"));
            if let Some(login) = credential.get_mut("login") {
                *login = Value::from(login.to_string().trim().to_string());
            }
            let env = request.env()?;
            let should_captcha = ret_value(
                env.model("res.users")
                    .call("_should_captcha_login", &[Value::Object(credential.clone())], &Object::new())
                    .await?,
            )?;
            if should_captcha.is_truthy() {
                env.model("ir.http")
                    .call("_verify_request_recaptcha_token", &[Value::from("login")], &Object::new())
                    .await?;
            }
            let mut session = request.session();
            let auth_info = odoo_http::session::authenticate(&mut session, &env, &credential).await?;
            request.set_session(session);
            let mut params = request.params().unwrap_or_default();
            params.insert("login_success".into(), Value::Bool(true));
            request.set_params(params);
            let uid = auth_info
                .get("uid")
                .and_then(Value::to_i64)
                .ok_or_else(|| OdooError::internal("KeyError: 'uid'"))?;
            let target = _login_redirect(uid, redirect.as_deref()).await?;
            request.redirect(&target, 303, true).await
        }
        .await;
        match login_attempt {
            Ok(response) => return Ok(response),
            Err(e) if matches!(e, OdooError::AccessDenied(_)) => {
                // `if e.args == odoo.exceptions.AccessDenied().args:` — the
                // default message means wrong credentials.
                if e.args() == OdooError::access_denied().args() {
                    values.insert("error".into(), Value::from("Wrong login/password"));
                } else {
                    values.insert("error".into(), e.args().first().cloned().unwrap_or(null));
                }
            }
            Err(e) => return Err(e),
        }
    } else {
        // if 'error' in request.params and request.params.get('error') == 'access':
        if params.get("error").and_then(Value::as_str) == Some("access") {
            values.insert(
                "error".into(),
                Value::from("Only employees can access this database. Please contact the administrator."),
            );
        }
    }

    if !values.contains_key("login") {
        if let Some(auth_login) = request.session().get("auth_login").filter(|value| value.is_truthy()) {
            values.insert("login".into(), auth_login.clone());
        }
    }

    if !odoo::config::config().list_db {
        values.insert("disable_database_manager".into(), Value::Bool(true));
    }

    let safe_redirect = redirect
        .as_deref()
        .filter(|redirect| redirect.starts_with('/') && !redirect.starts_with("//"));
    let disable_opengraph = safe_redirect.is_some_and(|redirect| redirect.starts_with("/odoo"));
    values.insert("disable_opengraph".into(), Value::Bool(disable_opengraph));
    if disable_opengraph {
        let url_root = base_url(request); // `request.httprequest.url_root`
        let safe_redirect = safe_redirect.unwrap_or_default();
        // try: values['og_url'] = urljoin(url_root, safe_redirect)
        // except ValueError: values['og_url'] = request.httprequest.url
        let og_url: Value = match odoo_tools::urls::urljoin(&url_root, safe_redirect) {
            Ok(og_url) => Value::from(og_url),
            Err(_) => Value::from(full_url(request)),
        };
        values.insert("og_url".into(), og_url);
        values
            .insert("og_title".into(), Value::from(og_title_from_path(&request.env()?, safe_redirect).await));
        values.insert(
            "og_image_url".into(),
            Value::from(odoo_tools::urls::urljoin(&url_root, "/web/static/img/og_image.png")?),
        );
        values.insert(
            "og_domain".into(),
            super::utils::urlsplit_hostname(&url_root).map(Value::from).unwrap_or(null),
        );
    }

    let mut response = render_template(request, "web.login", Some(values)).await?;
    set_header(&mut response, "Cache-Control", "no-cache")?;
    set_header(&mut response, "X-Frame-Options", "SAMEORIGIN")?;
    set_header(&mut response, "Content-Security-Policy", "frame-ancestors 'self'")?;
    Ok(response)
}

/// `Home.login_successful_external_user(**kwargs)` — `/web/login_successful`
/// (`type='http'`, `auth='user'`, `website=True`, `sitemap=False`).
///
/// Landing page after successful login for external users (unused when portal is installed).
async fn login_successful_external_user(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let valid_values: Object = args
        .kwargs
        .iter()
        .filter(|(key, _)| LOGIN_SUCCESSFUL_PARAMS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    render_template(req, "web.login_successful", Some(valid_values)).await
}

/// `Home.switch_to_admin()` — `/web/become` (`type='http'`, `auth='user'`,
/// `sitemap=False`, `readonly=True`).
async fn switch_to_admin(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let request = req;
    let env = request.env()?;
    let mut uid = env
        .user()
        .get("id")
        .await?
        .to_i64()
        .ok_or_else(|| OdooError::internal("request.env.user.id is not an integer"))?;
    let is_system = ret_value(
        env.user().call("_is_system", &[], &Object::new()).await?,
    )?;
    if is_system.is_truthy() {
        uid = SUPERUSER_ID;
        let mut session = request.session();
        session.set_uid(uid);
        request.set_session(session.clone());
        // invalidate session token cache as we've changed the uid
        env.transaction().invalidate_ormcache("default");
        let mut session = request.session();
        odoo_http::session::update_session_token(&mut session, &env).await?;
        request.set_session(session);
    }

    let target = _login_redirect(uid, None).await?;
    request.redirect(&target, 303, true).await
}

/// `Home.cloc_report()` — `/web/cloc` (`type="jsonrpc"`, `auth="user"`).
async fn cloc_report(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let is_admin = ret_value(
        env.user().call("_is_admin", &[], &Object::new()).await?,
    )?;
    if is_admin.is_truthy() {
        let mut c = odoo_tools::cloc::Cloc::new();
        // `c.count_env(self.env(su=True))` — the odoo-tools `count_env` takes
        // the environment as a placeholder `&Value` (its body is a `todo!()`
        // of the tools port; the integrator adapts the signature).
        c.count_env(&null);
        let report = c.report_as_dict();
        return jsonrpc_result(req, &Value::from_json(report));
    }
    jsonrpc_result(req, &v!({}))
}

/// `Home.health(db_server_status=False)` — `/web/health` (`type='http'`,
/// `auth='none'`, `save_session=False`).
async fn health(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let db_server_status = args
        .kwargs
        .get("db_server_status")
        .cloned()
        .unwrap_or(Value::Bool(false))
        .is_truthy();
    let mut health_info = vals! {"status": "pass"};
    let mut status = 200;
    if db_server_status {
        // try:
        //     odoo.sql_db.db_connect(config['db_system']).cursor().close()
        //     health_info['db_server_status'] = True
        // except psycopg2.Error: ...
        let db_system = odoo::config::config().db_system.clone().unwrap_or_else(|| "postgres".to_string());
        let attempt: OdooResult<()> = async {
            let connection = odoo::sql_db::db_connect(&db_system, false, false)?;
            let cr = connection.cursor(None).await?;
            cr.close().await
        }
        .await;
        match attempt {
            Ok(()) => {
                health_info.insert("db_server_status".into(), Value::Bool(true));
            }
            // except psycopg2.Error — the other errors propagate
            Err(e) if matches!(e, OdooError::Sql(_)) => {
                health_info.insert("db_server_status".into(), Value::Bool(false));
                health_info.insert("status".into(), Value::from("fail"));
                status = 500;
            }
            Err(e) => return Err(e),
        }
    }
    // `json.dumps(health_info)` — Python's default separators; the port's
    // `json_dumps` writes the same separators (`ensure_ascii` differs, the
    // payload is ASCII — see the status file, Deviations).
    let data = odoo_http::requestlib::json_dumps(&Value::Object(health_info));
    make_response_with_headers(
        req,
        data,
        &[("Content-Type", "application/json"), ("Cache-Control", "no-store")],
        status,
    )
    .await
}

/// `Home.robots(**kwargs)` — `/robots.txt` (`type='http'`, `auth="none"`).
async fn robots(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let allowed_routes = _get_allowed_robots_routes();
    let mut robots_content = vec!["User-agent: *".to_string(), "Disallow: /".to_string()];
    robots_content.extend(allowed_routes.iter().map(|route| format!("Allow: {route}")));

    make_response_with_headers(req, robots_content.join("\n"), &[("Content-Type", "text/plain")], 200).await
}

/// `Home._get_allowed_robots_routes()`: override this method to return a list
/// of allowed routes.
///
/// :return: A list of URL paths that should be allowed by robots.txt
///       Examples: ['/social_instagram/', '/sitemap.xml', '/web/']
fn _get_allowed_robots_routes() -> Vec<&'static str> {
    Vec::new()
}

/// The routes of `home.py`, in declaration order (each path of the Python
/// decorator is one route here).
pub fn defs() -> Vec<Route> {
    vec![
        // @route('/', type='http', auth="none")
        Route {
            path: "/",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            // the default of the decorator for auth='none'
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(index),
        },
        // @route(['/web', '/odoo', '/odoo/<path:subpath>', '/scoped_app/<path:subpath>'], type='http', auth="none", readonly=_web_client_readonly)
        Route {
            path: "/web",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Dynamic(web_client_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(web_client),
        },
        Route {
            path: "/odoo",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Dynamic(web_client_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(web_client),
        },
        Route {
            path: "/odoo/<path:subpath>",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Dynamic(web_client_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(web_client),
        },
        Route {
            path: "/scoped_app/<path:subpath>",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Dynamic(web_client_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(web_client),
        },
        // @route('/web/webclient/load_menus', type='http', auth='user', methods=['GET'], readonly=True, check_identity=False)
        Route {
            path: "/web/webclient/load_menus",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: vals! {"check_identity": false},
            handler: http_handler!(web_load_menus),
        },
        // @route('/web/login', type='http', auth='none', readonly=False, list_as_website_content=_lt("Login"))
        Route {
            path: "/web/login",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            // `_lt("Login")`: the lazy translation becomes the English source
            // string (translations are not ported).
            routing: vals! {"list_as_website_content": "Login"},
            handler: http_handler!(web_login),
        },
        // @route('/web/login_successful', type='http', auth='user', website=True, sitemap=False)
        Route {
            path: "/web/login_successful",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true, "sitemap": false},
            handler: http_handler!(login_successful_external_user),
        },
        // @route('/web/become', type='http', auth='user', sitemap=False, readonly=True)
        Route {
            path: "/web/become",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: vals! {"sitemap": false},
            handler: http_handler!(switch_to_admin),
        },
        // @route("/web/cloc", type="jsonrpc", auth="user")
        Route {
            path: "/web/cloc",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(cloc_report),
        },
        // @route('/web/health', type='http', auth='none', save_session=False)
        Route {
            path: "/web/health",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: Some(false),
            cors: None,
            routing: Object::new(),
            handler: http_handler!(health),
        },
        // @route(['/robots.txt'], type='http', auth="none")
        Route {
            path: "/robots.txt",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(robots),
        },
    ]
}
