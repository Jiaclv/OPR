//! Port of `odoo/addons/web/models/ir_http.py` (unit web-ir-http).
//!
//! The `web` extension of the abstract `ir.http` model: the bot detection,
//! the debug modes stored in the session, and the session information dicts
//! served to the web client (`session_info`, `get_frontend_session_info`).
//!
//! The Python methods read the global `request`; here they read
//! `odoo_http::root::request()`. `_sanitize_cookies` follows the port's
//! convention (requestlib.rs::Request::cookies): the hook receives the
//! cookies dict and returns the sanitized one, the write-back the Python
//! does by mutating the `MultiDict` in place; the `cids` normalization
//! itself is [`sanitize_cids`].
//!
//! The dict constructions of the two session info methods are factored into
//! [`session_info_dict`] / [`frontend_session_info_dict`], driven by
//! [`SessionInfoRequest`] (the `request.session` fields they read), and are
//! unit-tested without a database.

use std::sync::Arc;

use odoo::config;
use odoo::prelude::*;
use odoo::release;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields_temporal;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_http::facade::DEFAULT_MAX_CONTENT_LENGTH;
use odoo_http::root;
use odoo_http::session::Session;
use odoo_tools::misc;

/// `class IrHttp(models.AbstractModel): _inherit = 'ir.http'` — the `web`
/// extension of the HTTP routing model.
pub struct IrHttp;

impl IrHttp {
    /// `bots`: the substrings matched against the lowercased user agent.
    pub const BOTS: [&'static str; 21] = [
        "bot",
        "crawl",
        "slurp",
        "spider",
        "curl",
        "wget",
        "facebookexternalhit",
        "whatsapp",
        "trendsmapresolver",
        "pinterest",
        "instagram",
        "xrawler",
        "google-pagerenderer",
        "preview",
        "google-inspectiontool",
        "googleother",
        "meta-external",
        "meta-webindexer",
        "chatgpt-user",
        "claude-user",
        "perplexity-user",
    ];
}

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        // class IrHttp(models.AbstractModel): _inherit = 'ir.http'
        ModelMeta::extending(&["ir.http"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("is_a_bot", is_a_bot),
            Method::new("_sanitize_cookies", _sanitize_cookies).model(),
            Method::new("_get_debug_modes", _get_debug_modes),
            Method::new("_handle_debug", _handle_debug),
            Method::new("_pre_dispatch", _pre_dispatch).model(),
            Method::new("_post_logout", _post_logout).model(),
            Method::new("webclient_rendering_context", webclient_rendering_context),
            Method::new("color_scheme", color_scheme),
            Method::new("lazy_session_info", lazy_session_info).model(),
            Method::new("session_info", session_info),
            Method::new("get_frontend_session_info", get_frontend_session_info).model(),
            Method::new("get_currencies", get_currencies),
        ]
    }
}

/// The classes of this unit file, for `models::all()` (the Python file holds
/// a single class).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrHttp)]
}

odoo_orm::method! {
    /// `is_a_bot(cls)`: whether the user agent of the current request
    /// contains one of the `bots` substrings.
    async fn is_a_bot(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(_args, _kwargs).done()?;
        // user_agent = request.httprequest.user_agent.string.lower()
        let user_agent = root::request().header("user-agent").unwrap_or_default();
        Ok(Ret::Value(Value::from(is_bot_user_agent(&user_agent))))
    }
}

odoo_orm::method! {
    /// `_sanitize_cookies(cls, cookies)`: clean the cookies before the
    /// request is dispatched; `web` normalizes the `cids` cookie, whose
    /// values were comma-separated for backward compatibility.
    ///
    /// The Python method mutates the `MultiDict` in place; the port's
    /// convention (requestlib.rs::Request::cookies) is that the hook receives
    /// the cookies dict and returns the sanitized one — returning `None`
    /// keeps the dict as it was (the base hook is `pass`).
    async fn _sanitize_cookies(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let cookies: Object = p.get("cookies", Object::new())?;
        p.done()?;
        // super()._sanitize_cookies(cookies)
        cx.call_super(recs, args, kwargs).await?;
        // if cids := cookies.get('cids'):
        //     cookies['cids'] = '-'.join(cids.split(','))
        let cids = match cookies.get("cids").filter(|cids| cids.is_truthy()) {
            Some(Value::Str(cids)) => cids.clone(),
            Some(other) => {
                return Err(OdooError::internal(format!(
                    "the cids cookie must be a string, got {}",
                    other.type_name()
                )))
            }
            None => return Ok(Ret::None),
        };
        let mut cookies = cookies;
        cookies.insert("cids".to_string(), Value::from(sanitize_cids(&cids)));
        Ok(Ret::Value(Value::Object(cookies)))
    }
}

odoo_orm::method! {
    /// `_get_debug_modes(self)`: the debug mode names the session accepts.
    ///
    /// Debug mode is stored in session and should always be a string. It can
    /// be activated with an URL query string `debug=<mode>` where mode is
    /// either:
    /// - 'tests' to load tests assets
    /// - 'assets' to load assets non minified
    /// - any other truthy value to enable simple debug mode (to show some
    ///   technical feature, to show complete traceback in frontend error..)
    /// - any falsy value to disable debug mode
    ///
    /// You can use any truthy/falsy value from `str2bool` (eg: 'on', 'f'..).
    /// Multiple debug modes can be activated simultaneously, separated with
    /// a comma (eg: 'tests, assets').
    async fn _get_debug_modes(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python returns a set; the port keeps the four modes in a list.
        Ok(Ret::Value(v!(["", "1", "assets", "tests"])))
    }
}

odoo_orm::method! {
    /// `_handle_debug(cls)`: read the `debug` query parameter and normalize
    /// the debug modes of the session.
    async fn _handle_debug(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // debug = request.httprequest.args.get('debug')
        let debug = root::request().http_args().get("debug").cloned();
        if let Some(debug) = debug {
            // mode if mode in request.env['ir.http']._get_debug_modes() ...
            let modes = ret_value(
                root::request()
                    .env()?
                    .model("ir.http")
                    .call("_get_debug_modes", &[], &Object::new())
                    .await?,
            )?;
            let mode_names: Vec<&str> = modes
                .as_array()
                .map(|items| items.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut session = root::request().session();
            session.set_debug(debug_modes_string(debug.as_str(), &mode_names));
            root::request().set_session(session);
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_pre_dispatch(cls, rule, args)`: run before the endpoint of a
    /// request; `web` handles the debug modes after the generic pre-dispatch.
    async fn _pre_dispatch(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python: `super()._pre_dispatch(rule, args)` — the rule routing dict
        // and the path args pass through unchanged (the convention of
        // router.rs::serve_ir_http, see the base implementation).
        cx.call_super(recs, args, kwargs).await?;
        // Python: `cls._handle_debug()`
        recs.call("_handle_debug", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_post_logout(cls)`: clean the cookies after a logout; `web` drops
    /// the `cids` cookie.
    async fn _post_logout(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python: `super()._post_logout()`
        cx.call_super(recs, args, kwargs).await?;
        // Python: `request.future_response.set_cookie('cids', max_age=0)`
        root::request()
            .future_response()
            .set_cookie(
                "cids",
                "",
                Some(0),
                odoo_http::response::CookieExpiration::Session,
                None,
                None,
                false,
                false,
                None,
                "required",
            )
            .await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `webclient_rendering_context(self)`: the rendering context of the web
    /// client bootstrap (the color scheme and the session information).
    async fn webclient_rendering_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let color_scheme = ret_value(recs.call("color_scheme", &[], &Object::new()).await?)?;
        let session_info = ret_value(recs.call("session_info", &[], &Object::new()).await?)?;
        Ok(Ret::Value(v!({
            "color_scheme": color_scheme,
            "session_info": session_info,
        })))
    }
}

odoo_orm::method! {
    /// `color_scheme(self)`: the color scheme of the web client.
    async fn color_scheme(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!("light")))
    }
}

odoo_orm::method! {
    /// `lazy_session_info(self)`: the part of the session information the
    /// web client fetches lazily (the demo flag of the database).
    async fn lazy_session_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // bool(self.env['ir.module.module'].sudo().search_count([('demo', '=', True)]))
        let demo_count = ret_value(
            recs.model("ir.module.module")
                .sudo(true)
                .call("search_count", &[v!([v!(["demo", "=", true])])], &Object::new())
                .await?,
        )?;
        Ok(Ret::Value(v!({"is_demo": demo_count.is_truthy()})))
    }
}

odoo_orm::method! {
    /// `session_info(self)`: the session information served to the web
    /// client (`/web/session/get_session_info`, the web client bootstrap).
    async fn session_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let request = root::request();
        let mut session = request.session();
        // user_context = dict(self.env['res.users'].context_get()) if
        // session_uid else {}; when it differs from the session context, the
        // Python method writes it back to the session.
        let logged_in = session.uid_opt().is_some_and(|uid| uid != 0);
        let user_context = if logged_in {
            match ret_value(recs.model("res.users").call("context_get", &[], &Object::new()).await?)? {
                Value::Object(user_context) => user_context,
                other => {
                    return Err(OdooError::internal(format!(
                        "res.users.context_get() did not return a dict: {}",
                        other.py_repr()
                    )))
                }
            }
        } else {
            Object::new()
        };
        if logged_in && session.context() != Some(&user_context) {
            session.set("context", Value::Object(user_context.clone()));
            request.set_session(session);
        }

        let request_data = SessionInfoRequest::from_session(&request.session());
        let session_info = session_info_dict(recs, &request_data, user_context).await?;
        Ok(Ret::Value(session_info))
    }
}

odoo_orm::method! {
    /// `get_frontend_session_info(self)`: the session information served to
    /// the frontend pages (no user context, no companies).
    async fn get_frontend_session_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let request_data = SessionInfoRequest::from_session(&root::request().session());
        let session_info = frontend_session_info_dict(recs, &request_data).await?;
        Ok(Ret::Value(session_info))
    }
}

odoo_orm::method! {
    /// `get_currencies(self)`: the currencies of the database.
    ///
    /// Deprecated since 19.0 — use `get_all_currencies` on `res.currency`
    /// instead. (Python warns with a `DeprecationWarning` on call through the
    /// `deprecated` decorator; that decorator is dropped in the port, see
    /// `odoo_tools::func`.)
    async fn get_currencies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let currencies = ret_value(recs.model("res.currency").call("get_all_currencies", &[], &Object::new()).await?)?;
        Ok(Ret::Value(currencies))
    }
}

// ---------------------------------------------------------------------------
// Request-independent helpers of the odoo-http methods
// ---------------------------------------------------------------------------

/// The body of `is_a_bot`: any `bots` substring in the (lowercased) user
/// agent. We don't use regexp and ustr voluntarily; timeit has been done to
/// check the optimum method.
pub fn is_bot_user_agent(user_agent: &str) -> bool {
    let user_agent = user_agent.to_lowercase();
    IrHttp::BOTS.iter().any(|bot| user_agent.contains(bot))
}

/// The `cids` normalization of `_sanitize_cookies`:
/// `'-'.join(cids.split(','))`.
pub fn sanitize_cids(cids: &str) -> String {
    cids.split(',').collect::<Vec<_>>().join("-")
}

/// The comprehension of `_handle_debug`: normalize the comma-separated
/// `debug` query parameter against the valid modes. A mode that already is a
/// debug mode name is kept as is; any other mode becomes `'1'` when
/// `str2bool(mode, mode)` is truthy, `''` otherwise. `None` reads as `''`
/// (Python: `debug or ''`).
pub fn debug_modes_string(debug: Option<&str>, valid_modes: &[&str]) -> String {
    debug
        .unwrap_or("")
        .split(',')
        .map(|mode| {
            if valid_modes.contains(&mode) {
                mode.to_string()
            } else {
                // `str2bool(mode, mode)`: the default is the mode itself, so
                // `bool(mode)` — a non-empty mode string is truthy.
                let default = !mode.is_empty();
                let truthy = misc::str2bool(&Value::from(mode), Some(default)).unwrap_or(default);
                if truthy { "1".to_string() } else { String::new() }
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// `request.session.debug` as the `debug` input of the session info dicts: a
/// truthy string (Python reads the falsy values as disabled debug modes).
fn session_debug(debug: Value) -> Option<String> {
    match debug {
        Value::Str(debug) if !debug.is_empty() => Some(debug),
        _ => None,
    }
}

/// The `request.session` fields `session_info` and `get_frontend_session_info`
/// read (odoo-http). The two dict constructions
/// ([`session_info_dict`] / [`frontend_session_info_dict`]) take this struct,
/// so they are testable without a request; the methods build it with
/// [`SessionInfoRequest::from_session`].
pub struct SessionInfoRequest {
    /// `request.session.uid`: the logged-in user id, `None` when the request
    /// is not authenticated (Python: a falsy `None`).
    pub session_uid: Option<i64>,
    /// `request.session.context` (read for `bundle_params.lang` in the
    /// frontend session info).
    pub session_context: Object,
    /// `request.session.debug`: the debug modes of the session (the joined
    /// string), falsy when debug is disabled.
    pub debug: Option<String>,
    /// `request.session.get('_device_salt', False)` (TODO (v20): remove
    /// backward compatibility).
    pub device_salt: Value,
    /// `request.session.get('profile_session')`.
    pub profile_session: Value,
    /// `request.session.get('profile_collectors')`.
    pub profile_collectors: Value,
    /// `request.session.get('profile_params')`.
    pub profile_params: Value,
}

impl SessionInfoRequest {
    /// The session fields of the current request.
    pub fn from_session(session: &Session) -> SessionInfoRequest {
        SessionInfoRequest {
            session_uid: session.uid_opt(),
            session_context: session.context().cloned().unwrap_or_default(),
            debug: session_debug(session.debug()),
            device_salt: session.get("_device_salt").cloned().unwrap_or(v!(false)),
            profile_session: session.get("profile_session").cloned().unwrap_or(null),
            profile_collectors: session.get("profile_collectors").cloned().unwrap_or(null),
            profile_params: session.get("profile_params").cloned().unwrap_or(null),
        }
    }
}

/// The dict of `session_info` (web/models/ir_http.py:87) — the request-side
/// inputs are in ``request``, the user context is computed by the method (it
/// writes it back to the session when it differs).
pub async fn session_info_dict(
    recs: &Records,
    request: &SessionInfoRequest,
    user_context: Object,
) -> OdooResult<Value> {
    let user = recs.env().user();
    let session_uid = request.session_uid;
    // Python: `if session_uid:` — a truthiness test on the uid.
    let logged_in = session_uid.is_some_and(|uid| uid != 0);

    let icp_sudo = recs.model("ir.config_parameter").sudo(true);
    let max_file_upload_size = ret_value(
        icp_sudo
            .call(
                "get_int",
                &[v!("web.max_file_upload_size"), Value::from(DEFAULT_MAX_CONTENT_LENGTH as i64)],
                &Object::new(),
            )
            .await?,
    )?;
    let is_internal_user = ret_value(user.call("_is_internal", &[], &Object::new()).await?)?.is_truthy();

    let device_salt = if ret_value(
        icp_sudo.call("get_bool", &[v!("base.session_check_device")], &Object::new()).await?,
    )?
    .is_truthy()
        && logged_in
    {
        request.device_salt.clone()
    } else {
        v!(false)
    };

    let is_system = if logged_in {
        ret_value(user.call("_is_system", &[], &Object::new()).await?)?.is_truthy()
    } else {
        false
    };
    let is_admin = if logged_in {
        ret_value(user.call("_is_admin", &[], &Object::new()).await?)?.is_truthy()
    } else {
        false
    };
    let is_public = ret_value(user.call("_is_public", &[], &Object::new()).await?)?.is_truthy();
    let is_regular_user = if logged_in {
        ret_value(user.call("_is_regular", &[], &Object::new()).await?)?.is_truthy()
    } else {
        false
    };

    let registry_hash = webclient_registry_hash(recs).await?;

    // `self.env['res.users.settings']._find_or_create_for_user(user)
    //     ._res_users_settings_format()`
    let user_settings = ret_records(
        recs.model("res.users.settings")
            .call("_find_or_create_for_user", &[user.id()?.to_value()], &Object::new())
            .await?,
    )?;
    let user_settings = ret_value(user_settings.call("_res_users_settings_format", &[], &Object::new()).await?)?;

    let name = user.get("name").await?;
    let username = user.get("login").await?;
    let quick_login = ret_value(
        icp_sudo.call("get_bool", &[v!("web.quick_login"), v!(true)], &Object::new()).await?,
    )?;
    let partner = user.recs("partner_id").await?;
    let partner_write_date = fields_temporal::datetime_to_string(&partner.get("write_date").await?)?;
    let partner_display_name = partner.get("display_name").await?;
    let partner_id = if logged_in && !partner.is_empty() {
        partner.id()?.to_value()
    } else {
        null
    };
    let web_base_url = ret_value(icp_sudo.call("get_str", &[v!("web.base.url")], &Object::new()).await?)?;
    let active_ids_limit = ret_value(
        icp_sudo.call("get_int", &[v!("web.active_ids_limit")], &Object::new()).await?,
    )?;
    // `or 20000`: a falsy configured value falls back on the default.
    let active_ids_limit = if active_ids_limit.is_truthy() { active_ids_limit } else { v!(20000) };
    let action_id = user.recs("action_id").await?;
    let home_action_id = optional_id(&action_id)?;
    let currencies = ret_value(recs.model("res.currency").call("get_all_currencies", &[], &Object::new()).await?)?;

    // `request.session.context['lang']`: the session context has been
    // replaced by `user_context` above when they differed, so this always
    // reads `user_context['lang']`.
    let bundle_lang = user_context
        .get("lang")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'lang'"))?;

    // `self._get_cached_web_translations_hash(self._get_web_translations_modules(),
    //  self._get_web_translations_lang(user_context.get('lang')))` — the base
    // `ir.http` methods, called by name.
    let modules = ret_value(recs.call("_get_web_translations_modules", &[], &Object::new()).await?)?;
    let lang = ret_value(
        recs.call("_get_web_translations_lang", &[user_context.get("lang").cloned().unwrap_or(null)], &Object::new())
            .await?,
    )?;
    let translation_hash = ret_value(recs.call("_get_cached_web_translations_hash", &[modules, lang], &Object::new()).await?)?;

    let allow_export = if logged_in {
        ret_value(user.call("has_group", &[v!("base.group_allow_export")], &Object::new()).await?)?.is_truthy()
    } else {
        false
    };

    let mut session_info = vals! {
        "uid": session_uid.map(Value::from).unwrap_or(null),
        "device_salt": device_salt,
        "is_system": is_system,
        "is_admin": is_admin,
        "is_public": is_public,
        "is_internal_user": is_internal_user,
        "is_regular_user": is_regular_user,
        "user_context": Value::Object(user_context),
        "db": recs.env().cr().dbname(),
        "registry_hash": registry_hash,
        "user_settings": user_settings,
        "server_version": release::VERSION,
        "server_version_info": v!([
            release::VERSION_MAJOR,
            release::VERSION_MINOR,
            release::VERSION_MICRO,
            release::RELEASE_LEVEL,
            release::RELEASE_SERIAL,
        ]),
        "support_url": "https://www.odoo.com/buy",
        "name": name,
        "username": username,
        "quick_login": quick_login,
        "partner_write_date": partner_write_date,
        "partner_display_name": partner_display_name,
        "partner_id": partner_id,
        "web.base.url": web_base_url,
        "active_ids_limit": active_ids_limit,
        "profile_session": request.profile_session.clone(),
        "profile_collectors": request.profile_collectors.clone(),
        "profile_params": request.profile_params.clone(),
        "max_file_upload_size": max_file_upload_size,
        "home_action_id": home_action_id,
        "currencies": currencies,
        "bundle_params": v!({"lang": bundle_lang}),
        "translation_hash": translation_hash,
        "test_mode": config::config().test_enable,
        "view_info": view_info(recs).await?,
        "groups": v!({"base.group_allow_export": allow_export}),
    };
    if let Some(debug) = request.debug.as_deref().filter(|debug| !debug.is_empty()) {
        // `session_info['bundle_params']['debug'] = request.session.debug`
        match session_info.get_mut("bundle_params") {
            Some(Value::Object(bundle_params)) => {
                bundle_params.insert("debug".to_string(), Value::from(debug));
            }
            _ => return Err(OdooError::internal("KeyError: 'bundle_params'")),
        }
    }
    if is_internal_user {
        // We need sudo since a user may not have access to ancestor companies
        // We use `_get_company_ids` because it is cached and we sudo it
        // because env.user return a sudo user.
        let company_ids = ret_value(user.call("_get_company_ids", &[], &Object::new()).await?)?
            .to_ids()
            .ok_or_else(|| OdooError::internal("user._get_company_ids() did not return a list of ids"))?;
        let user_companies = recs.model("res.company").browse(company_ids).sudo(true);
        let parent_ids = user_companies.recs("parent_ids").await?;
        let disallowed_ancestor_companies_sudo = parent_ids.difference(&user_companies)?;
        let all_companies_in_hierarchy_sudo = disallowed_ancestor_companies_sudo.concat_one(&user_companies)?;

        let current_company = optional_id(&user.recs("company_id").await?)?;

        let mut allowed_companies = Object::new();
        for comp in user_companies.iter() {
            let comp_id = comp.id()?;
            let key = company_key(comp_id.clone())?;
            let child_ids = comp.recs("child_ids").await?.intersect(&all_companies_in_hierarchy_sudo)?;
            allowed_companies.insert(
                key,
                v!({
                    "id": comp_id.to_value(),
                    "name": comp.get("name").await?,
                    "sequence": comp.get("sequence").await?,
                    "child_ids": Value::from_vec(child_ids.int_ids()?),
                    "parent_id": optional_id(&comp.recs("parent_id").await?)?,
                    "currency_id": optional_id(&comp.recs("currency_id").await?)?,
                }),
            );
        }

        let mut disallowed_companies = Object::new();
        for comp in disallowed_ancestor_companies_sudo.iter() {
            let comp_id = comp.id()?;
            let key = company_key(comp_id.clone())?;
            let child_ids = comp.recs("child_ids").await?.intersect(&all_companies_in_hierarchy_sudo)?;
            disallowed_companies.insert(
                key,
                v!({
                    "id": comp_id.to_value(),
                    "name": comp.get("name").await?,
                    "sequence": comp.get("sequence").await?,
                    "child_ids": Value::from_vec(child_ids.int_ids()?),
                    "parent_id": optional_id(&comp.recs("parent_id").await?)?,
                }),
            );
        }

        // `session_info.update({...})`
        session_info.insert(
            "user_companies".to_string(),
            v!({
                "current_company": current_company,
                "allowed_companies": Value::Object(allowed_companies),
                "disallowed_ancestor_companies": Value::Object(disallowed_companies),
            }),
        );
        session_info.insert("show_effect".to_string(), v!(true));
    }
    Ok(Value::Object(session_info))
}

/// The dict of `get_frontend_session_info` (web/models/ir_http.py:190): the
/// frontend flavor of the session information (no user context, no
/// companies).
pub async fn frontend_session_info_dict(recs: &Records, request: &SessionInfoRequest) -> OdooResult<Value> {
    let user = recs.env().user();
    let session_uid = request.session_uid;
    // Python: `if session_uid:` — a truthiness test on the uid.
    let logged_in = session_uid.is_some_and(|uid| uid != 0);

    let is_admin = if logged_in {
        ret_value(user.call("_is_admin", &[], &Object::new()).await?)?.is_truthy()
    } else {
        false
    };
    let is_system = if logged_in {
        ret_value(user.call("_is_system", &[], &Object::new()).await?)?.is_truthy()
    } else {
        false
    };
    let is_public = ret_value(user.call("_is_public", &[], &Object::new()).await?)?.is_truthy();
    let is_internal_user = ret_value(user.call("_is_internal", &[], &Object::new()).await?)?.is_truthy();

    let icp_sudo = recs.model("ir.config_parameter").sudo(true);
    let show_effect = ret_value(
        icp_sudo.call("get_bool", &[v!("base_setup.show_effect")], &Object::new()).await?,
    )?
    .is_truthy();
    let currencies = ret_value(recs.model("res.currency").call("get_all_currencies", &[], &Object::new()).await?)?;
    let quick_login = ret_value(
        icp_sudo.call("get_bool", &[v!("web.quick_login"), v!(true)], &Object::new()).await?,
    )?;
    let registry_hash = webclient_registry_hash(recs).await?;

    // `request.session.context['lang']`
    let bundle_lang = request
        .session_context
        .get("lang")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'lang'"))?;

    let mut session_info = vals! {
        "is_admin": is_admin,
        "is_system": is_system,
        "is_public": is_public,
        "is_internal_user": is_internal_user,
        "is_website_user": if logged_in { is_public } else { false },
        "uid": session_uid.map(Value::from).unwrap_or(null),
        "registry_hash": registry_hash,
        "is_frontend": true,
        "profile_session": request.profile_session.clone(),
        "profile_collectors": request.profile_collectors.clone(),
        "profile_params": request.profile_params.clone(),
        "show_effect": show_effect,
        "currencies": currencies,
        "quick_login": quick_login,
        "bundle_params": v!({"lang": bundle_lang}),
        "server_version": release::VERSION,
        "server_version_info": v!([
            release::VERSION_MAJOR,
            release::VERSION_MINOR,
            release::VERSION_MICRO,
            release::RELEASE_LEVEL,
            release::RELEASE_SERIAL,
        ]),
        "test_mode": config::config().test_enable,
    };
    if let Some(debug) = request.debug.as_deref().filter(|debug| !debug.is_empty()) {
        // `session_info['bundle_params']['debug'] = request.session.debug`
        match session_info.get_mut("bundle_params") {
            Some(Value::Object(bundle_params)) => {
                bundle_params.insert("debug".to_string(), Value::from(debug));
            }
            _ => return Err(OdooError::internal("KeyError: 'bundle_params'")),
        }
    }
    Ok(Value::Object(session_info))
}

/// `hmac(self.env(su=True), "webclient-cache", self.env.registry.registry_sequence)`:
/// the hash of the webclient cache. The Python `misc.hmac` reads the
/// `database.secret` parameter from the (sudoed) environment when no secret
/// is given — the same lookup, inlined here on the sudoed
/// `ir.config_parameter`.
async fn webclient_registry_hash(recs: &Records) -> OdooResult<Value> {
    let secret = ret_value(
        recs.model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[v!("database.secret")], &Object::new())
            .await?,
    )?;
    let secret = secret.as_str().unwrap_or("").as_bytes().to_vec();
    let registry_sequence = recs.env().registry().registry_sequence();
    let hash = misc::hmac("webclient-cache", &Value::from(registry_sequence), &secret, misc::HashFunction::Sha256)?;
    Ok(Value::from(hash))
}

/// `self.env['ir.ui.view'].get_view_info()` — a value of the dict literal in
/// Python; factored out for readability.
async fn view_info(recs: &Records) -> OdooResult<Value> {
    ret_value(recs.model("ir.ui.view").call("get_view_info", &[], &Object::new()).await?)
}

/// `recordset.id`: the id of a singleton recordset as a value, `null` for
/// the empty recordset (Python: `empty_recordset.id` is `None`).
fn optional_id(recs: &Records) -> OdooResult<Value> {
    if recs.is_empty() {
        Ok(null)
    } else {
        Ok(recs.id()?.to_value())
    }
}

/// The key of a company entry (`comp.id`, a string in the JSON the client
/// receives).
fn company_key(comp_id: Id) -> OdooResult<String> {
    match comp_id.as_i64() {
        Some(db_id) => Ok(db_id.to_string()),
        None => Err(OdooError::internal(format!("company without a database id: {comp_id:?}"))),
    }
}

/// The `Value` of a call result (`Ret` → `Value`; `None` becomes `null`).
fn ret_value(ret: Ret) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal("expected a value, got a recordset")),
    }
}

/// The recordset of a call result (`Ret` → `Records`).
fn ret_records(ret: Ret) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Err(OdooError::internal("expected a recordset, got None")),
        Ret::Value(_) => Err(OdooError::internal("expected a recordset, got a value")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::MethodFn;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    // -----------------------------------------------------------------------
    // A no-database fixture: a registry of stub models whose methods return
    // canned values read from the environment context, like the tests of
    // `odoo-orm` (`Environment::detached` + primed caches).
    // -----------------------------------------------------------------------

    /// Drive an async test to completion without a runtime: the futures under
    /// test complete without external wakeups, a no-op waker is enough (the
    /// unit crate has no tokio dependency).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        fn noop(_: *const ()) {}
        fn clone_fn(data: *const ()) -> RawWaker {
            RawWaker::new(data, &VTABLE)
        }
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone_fn, noop, noop, noop);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
                return output;
            }
            std::thread::yield_now();
        }
    }

    odoo_orm::method! {
        /// Test stand-in: returns the canned value of the context key
        /// `test_ret_<method>` (`null` when absent).
        async fn test_stub(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = (args, kwargs);
            let key = format!("test_ret_{}", cx.method_name());
            Ok(Ret::Value(recs.env().context().get(&key).cloned().unwrap_or(null)))
        }
    }

    odoo_orm::method! {
        /// The base `_sanitize_cookies` hook (`pass`), the tail of the fixture
        /// chain the web override calls super into.
        async fn base_sanitize_cookies_pass(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::None)
        }
    }

    odoo_orm::method! {
        /// Test stand-in: echoes its first positional argument.
        async fn test_echo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = (recs, kwargs);
            Ok(Ret::Value(args.first().cloned().unwrap_or(null)))
        }
    }

    odoo_orm::method! {
        /// Test stand-in for `ir.config_parameter.get_int/get_bool/get_str`:
        /// the parameters live in the context object `test_params`, falling
        /// back on the `default` argument like the Python methods do.
        async fn test_icp_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let key: String = p.get("key", String::new())?;
            let default: Option<Value> = p.opt("default")?;
            p.done()?;
            let params = match recs.env().context().get("test_params") {
                Some(Value::Object(params)) => params.clone(),
                _ => Object::new(),
            };
            Ok(Ret::Value(params.get(&key).cloned().or(default).unwrap_or(null)))
        }
    }

    odoo_orm::method! {
        /// Test stand-in for `res.users.settings._find_or_create_for_user(user)`:
        /// browses the settings of the id passed as argument (the Python
        /// method finds or creates them in the database).
        async fn test_find_or_create_for_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = kwargs;
            let user_id = args.first().and_then(Value::as_i64).unwrap_or(0);
            Ok(Ret::Records(recs.env().model("res.users.settings").browse(vec![Id::Db(user_id)])))
        }
    }

    /// Register a stand-in implementation under `name`.
    fn register(class: &mut ModelClass, name: &'static str, func: MethodFn) {
        class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![Method::new(name, func)])));
    }

    /// The fixture registry: the class under test (with stand-ins for the
    /// base `ir.http` methods) and the stub models the dicts read.
    fn test_registry() -> Registry {
        let mut registry = Registry::init("test_db", Vec::new());

        let mut ir_http = ModelClass::new("ir.http", IrHttp.meta());
        for method in IrHttp.methods() {
            register(&mut ir_http, method.name, method.func);
        }
        // the web `_sanitize_cookies` calls super: the fixture chain carries
        // the base `pass` body behind the web override, like the merged
        // registry of the real `_inherit = 'ir.http'` model does
        let sanitize = IrHttp
            .methods()
            .iter()
            .find(|method| method.name == "_sanitize_cookies")
            .expect("the _sanitize_cookies method")
            .func;
        ir_http.methods.insert(
            "_sanitize_cookies".to_string(),
            Arc::new(MethodChain::from_methods(vec![
                Method::new("_sanitize_cookies", sanitize),
                Method::new("_sanitize_cookies", base_sanitize_cookies_pass),
            ])),
        );
        // stand-ins for the base `ir.http` methods the dict reads by name
        register(&mut ir_http, "_get_web_translations_modules", test_stub);
        register(&mut ir_http, "_get_web_translations_lang", test_echo);
        register(&mut ir_http, "_get_cached_web_translations_hash", test_stub);
        registry.set_model("ir.http", Arc::new(ir_http));

        let mut icp = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        icp.fields.insert("id".into(), FieldDef::id());
        register(&mut icp, "get_int", test_icp_get);
        register(&mut icp, "get_bool", test_icp_get);
        register(&mut icp, "get_str", test_icp_get);
        registry.set_model("ir.config_parameter", Arc::new(icp));

        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        users.fields.insert("name".into(), FieldDef::char("name"));
        users.fields.insert("login".into(), FieldDef::char("login"));
        users.fields.insert("partner_id".into(), FieldDef::many2one("partner_id", "res.partner"));
        users.fields.insert("company_id".into(), FieldDef::many2one("company_id", "res.company"));
        users.fields.insert("action_id".into(), FieldDef::many2one("action_id", "ir.actions.actions"));
        register(&mut users, "context_get", test_stub);
        register(&mut users, "_is_internal", test_stub);
        register(&mut users, "_is_system", test_stub);
        register(&mut users, "_is_admin", test_stub);
        register(&mut users, "_is_public", test_stub);
        register(&mut users, "_is_regular", test_stub);
        register(&mut users, "has_group", test_stub);
        register(&mut users, "_get_company_ids", test_stub);
        registry.set_model("res.users", Arc::new(users));

        let mut partners = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partners.fields.insert("id".into(), FieldDef::id());
        partners.fields.insert("display_name".into(), FieldDef::char("display_name"));
        partners.fields.insert("write_date".into(), FieldDef::datetime("write_date"));
        registry.set_model("res.partner", Arc::new(partners));

        let mut companies = ModelClass::new("res.company", ModelMeta::new("res.company"));
        companies.fields.insert("id".into(), FieldDef::id());
        companies.fields.insert("name".into(), FieldDef::char("name"));
        companies.fields.insert("sequence".into(), FieldDef::integer("sequence"));
        companies.fields.insert("parent_id".into(), FieldDef::many2one("parent_id", "res.company"));
        companies.fields.insert(
            "child_ids".into(),
            FieldDef::one2many("child_ids", "res.company", "parent_id"),
        );
        companies.fields.insert("currency_id".into(), FieldDef::many2one("currency_id", "res.currency"));
        companies.fields.insert(
            "parent_ids".into(),
            FieldDef::many2many("parent_ids", "res.company", "company_relation", "parent_id", "child_id"),
        );
        registry.set_model("res.company", Arc::new(companies));

        let mut currencies = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        currencies.fields.insert("id".into(), FieldDef::id());
        currencies.fields.insert("name".into(), FieldDef::char("name"));
        register(&mut currencies, "get_all_currencies", test_stub);
        registry.set_model("res.currency", Arc::new(currencies));

        let mut views = ModelClass::new("ir.ui.view", ModelMeta::new("ir.ui.view"));
        views.fields.insert("id".into(), FieldDef::id());
        register(&mut views, "get_view_info", test_stub);
        registry.set_model("ir.ui.view", Arc::new(views));

        let mut settings = ModelClass::new("res.users.settings", ModelMeta::new("res.users.settings"));
        settings.fields.insert("id".into(), FieldDef::id());
        register(&mut settings, "_find_or_create_for_user", test_find_or_create_for_user);
        register(&mut settings, "_res_users_settings_format", test_stub);
        registry.set_model("res.users.settings", Arc::new(settings));

        let mut modules = ModelClass::new("ir.module.module", ModelMeta::new("ir.module.module"));
        modules.fields.insert("id".into(), FieldDef::id());
        register(&mut modules, "search_count", test_stub);
        registry.set_model("ir.module.module", Arc::new(modules));

        let mut actions = ModelClass::new("ir.actions.actions", ModelMeta::new("ir.actions.actions"));
        actions.fields.insert("id".into(), FieldDef::id());
        registry.set_model("ir.actions.actions", Arc::new(actions));

        registry
    }

    /// An `ir.http` recordset on a detached environment carrying `context`
    /// (the canned answers of the stubs), with `overrides` standing in for
    /// methods the tests cannot run (the request-bound `session_info`).
    fn test_ir_http_overrides(context: Object, overrides: &[(&'static str, MethodFn)]) -> Records {
        let mut registry = test_registry();
        if !overrides.is_empty() {
            let mut class = registry.get_model("ir.http").expect("ir.http").as_ref().clone();
            for (name, func) in overrides {
                register(&mut class, name, *func);
            }
            registry.set_model("ir.http", Arc::new(class));
        }
        let env = Environment::detached(Arc::new(registry));
        let env = env.derived(None, Some(context), None).expect("derived test env");
        env.model("ir.http")
    }

    /// An `ir.http` recordset without extra stand-ins.
    fn test_ir_http(context: Object) -> Records {
        test_ir_http_overrides(context, &[])
    }

    /// Prime the cache of one record, field by field (the fixture has no
    /// database; `Cache::set` skips the conversions `update_cache` runs,
    /// one of which is still a `todo!` for relational fields in odoo-orm).
    async fn prime(recs: &Records, model: &str, id: i64, values: Object) {
        let env = recs.env();
        let class = env.registry().get_model(model).expect("registered model");
        let record = env.model(model).browse(vec![Id::Db(id)]);
        for (name, value) in values {
            let field = class
                .field(&name)
                .unwrap_or_else(|| panic!("no field {model}.{name}"))
                .clone();
            env.cache().set(&record, &field, value, false).await.expect("cache priming");
        }
    }

    /// Prime the current user (`env.user()`) and its partner.
    async fn prime_user(recs: &Records) {
        let uid = recs.env().user().id().expect("user id").as_i64().expect("database id");
        prime(
            recs,
            "res.users",
            uid,
            vals! {
                "name": "Mitchel Admin",
                "login": "admin",
                "company_id": 1,
                "partner_id": 100,
                "action_id": null,
            },
        )
        .await;
        let write_date =
            NaiveDateTime::parse_from_str("2026-01-15 08:30:00", "%Y-%m-%d %H:%M:%S").expect("datetime");
        prime(
            recs,
            "res.partner",
            100,
            vals! {
                "display_name": "Mitchel Admin",
                "write_date": Value::Datetime(write_date),
            },
        )
        .await;
    }

    /// The mapping of a dict value (test helper).
    fn obj(value: &Value) -> &Object {
        match value {
            Value::Object(map) => map,
            other => panic!("not a dict: {other:?}"),
        }
    }

    /// The `SessionInfoRequest` of a request reading `request.session`.
    fn session_request(session_uid: Option<i64>, debug: Option<&str>) -> SessionInfoRequest {
        SessionInfoRequest {
            session_uid,
            session_context: vals! {"lang": "fr_FR"},
            debug: debug.map(str::to_string),
            device_salt: v!(false),
            profile_session: null,
            profile_collectors: null,
            profile_params: null,
        }
    }

    /// The user context of a logged-in user (`res.users.context_get()`).
    fn user_context() -> Object {
        vals! {"lang": "en_US", "tz": "UTC"}
    }

    /// The canned answers of a logged-in internal user.
    fn internal_user_context() -> Object {
        vals! {
            "test_ret__is_internal": true,
            "test_ret__is_system": true,
            "test_ret__is_admin": true,
            "test_ret__is_public": false,
            "test_ret__is_regular": true,
            "test_ret_has_group": true,
            "test_ret__get_company_ids": v!([1, 4, 3, 6]),
            "test_ret__get_cached_web_translations_hash": "",
            "test_ret_get_all_currencies": v!({"EUR": v!({"symbol": "\u{20ac}"})}),
            "test_ret_get_view_info": v!({"activity": v!({"type": "string"})}),
            "test_ret__res_users_settings_format": v!({"insufficient_disk_space": false}),
            "test_ret_session_info": v!({"uid": 5}),
            "test_params": v!({
                "database.secret": "test-database-secret",
                "web.base.url": "http://localhost:8069",
                "web.quick_login": true,
                "base.session_check_device": false,
            }),
        }
    }

    /// Prime the company fixture of `web/tests/test_session_info.py`:
    /// companies A(1), B(2), C(3), B Branch(4, parent B), C Branch(5, parent
    /// C), C Branch Branch(6, parent C Branch).
    async fn prime_companies(recs: &Records) {
        let companies: [(i64, &str, i64, Value, Value, Value); 6] = [
            (1, "A", 1, null, v!([]), v!(1)),
            (2, "B", 2, null, v!([4]), v!(1)),
            (3, "C", 3, null, v!([5]), v!(1)),
            (4, "B Branch", 4, Value::from(2), v!([]), v!(1)),
            (5, "C Branch", 5, Value::from(3), v!([6]), v!(1)),
            (6, "C Branch Branch", 6, Value::from(5), v!([]), v!(1)),
        ];
        for (id, name, sequence, parent_id, child_ids, currency_id) in companies {
            // `parent_ids`: the ancestors of the company, stored like
            // `_compute_parent_ids` would cache them.
            let parent_ids = match parent_id.as_i64() {
                Some(parent) => Value::from_vec(vec![parent]),
                None => v!([]),
            };
            prime(
                recs,
                "res.company",
                id,
                vals! {
                    "name": name,
                    "sequence": sequence,
                    "parent_id": parent_id,
                    "child_ids": child_ids,
                    "currency_id": currency_id,
                    "parent_ids": parent_ids,
                },
            )
            .await;
        }
    }

    // -----------------------------------------------------------------------
    // The pure helpers
    // -----------------------------------------------------------------------

    #[test]
    fn test_is_bot_user_agent() {
        assert!(!is_bot_user_agent(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/120.0"
        ));
        assert!(!is_bot_user_agent("python-requests/2.31"));
        assert!(!is_bot_user_agent(""));
        // any of the `bots` substrings, case-insensitive
        assert!(is_bot_user_agent("curl/8.5.0"));
        assert!(is_bot_user_agent("Mozilla/5.0 (compatible; Googlebot/2.1)"));
        assert!(is_bot_user_agent("Google-InspectionTool/1.0"));
        assert!(is_bot_user_agent("ChatGPT-User/1.0"));
        assert!(is_bot_user_agent("Claude-User/1.0"));
        assert!(is_bot_user_agent("facebookexternalhit/1.1"));
        assert!(is_bot_user_agent("Meta-ExternalAgent/1.1"));
        assert!(is_bot_user_agent("Perplexity-User/1.0"));
    }

    #[test]
    fn test_sanitize_cids() {
        assert_eq!(sanitize_cids("1,3"), "1-3");
        assert_eq!(sanitize_cids("7"), "7");
        assert_eq!(sanitize_cids(""), "");
        // the repeated commas of the old format survive (split/join, not a
        // deduplication)
        assert_eq!(sanitize_cids("1,,3"), "1--3");
    }

    /// `_sanitize_cookies` through the model calling convention: the
    /// sanitized dict is returned (the write-back the Python does by mutating
    /// the dict in place); without a truthy `cids` the dict is unchanged
    /// (`None`, like the base `pass` hook).
    #[test]
    fn test_sanitize_cookies_method() {
        let recs = test_ir_http(Object::new());
        let ret = block_on(
            recs.call("_sanitize_cookies", &[v!({"cids": "1,3", "other": "x"})], &Object::new()),
        )
        .unwrap();
        match ret {
            Ret::Value(Value::Object(cookies)) => {
                assert_eq!(cookies.get("cids").and_then(Value::as_str), Some("1-3"));
                assert_eq!(cookies.get("other").and_then(Value::as_str), Some("x"));
            }
            other => panic!("expected the sanitized dict, got {other:?}"),
        }

        // no `cids`, or a falsy one: `None`
        let ret = block_on(recs.call("_sanitize_cookies", &[v!({"a": 1})], &Object::new())).unwrap();
        assert!(matches!(ret, Ret::None));
        let ret = block_on(recs.call("_sanitize_cookies", &[v!({"cids": ""})], &Object::new())).unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[test]
    fn test_debug_modes_string() {
        let modes = ["", "1", "assets", "tests"];
        // a valid mode is kept as is
        assert_eq!(debug_modes_string(Some("1"), &modes), "1");
        assert_eq!(debug_modes_string(Some("assets"), &modes), "assets");
        assert_eq!(debug_modes_string(Some("tests,assets"), &modes), "tests,assets");
        // several modes, one of them with a space (not a mode name, truthy
        // per str2bool -> '1')
        assert_eq!(debug_modes_string(Some("tests, 1"), &modes), "tests,1");
        // an unknown truthy mode becomes '1'
        assert_eq!(debug_modes_string(Some("garbage"), &modes), "1");
        assert_eq!(debug_modes_string(Some("on"), &modes), "1");
        // a falsy mode becomes ''
        assert_eq!(debug_modes_string(Some("off"), &modes), "");
        assert_eq!(debug_modes_string(Some("0"), &modes), "");
        // '' is itself a mode name
        assert_eq!(debug_modes_string(Some(""), &modes), "");
        // a trailing comma keeps the empty (valid) mode
        assert_eq!(debug_modes_string(Some("assets,"), &modes), "assets,");
        // None reads as '' (Python: `debug or ''`)
        assert_eq!(debug_modes_string(None, &modes), "");
    }

    #[test]
    fn test_session_debug() {
        // a stored debug mode string reads back; the falsy values read as
        // absent (`if request.session.debug:`)
        assert_eq!(session_debug(v!("tests")).as_deref(), Some("tests"));
        assert_eq!(session_debug(v!("")), None);
        assert_eq!(session_debug(null), None);
        assert_eq!(session_debug(v!(false)), None);
    }

    #[test]
    fn test_session_info_request_from_session() {
        let session = Session::new(
            vals! {
                "uid": 5,
                "context": v!({"lang": "fr_FR"}),
                "debug": "tests",
                "_device_salt": "salt42",
                "profile_session": 1,
            },
            "abc",
            true,
        );
        let request = SessionInfoRequest::from_session(&session);
        assert_eq!(request.session_uid, Some(5));
        assert_eq!(
            request.session_context.get("lang").and_then(Value::as_str),
            Some("fr_FR")
        );
        assert_eq!(request.debug.as_deref(), Some("tests"));
        assert_eq!(request.device_salt.as_str(), Some("salt42"));
        assert_eq!(request.profile_session.as_i64(), Some(1));
        assert!(request.profile_collectors.is_null());
        assert!(request.profile_params.is_null());

        // an anonymous session: no uid, no debug
        let session = Session::new(vals! {"uid": null, "debug": ""}, "abc", true);
        let request = SessionInfoRequest::from_session(&session);
        assert_eq!(request.session_uid, None);
        assert_eq!(request.debug, None);
        assert_eq!(request.device_salt.as_bool(), Some(false), "`get('_device_salt', False)`");
    }

    // -----------------------------------------------------------------------
    // The model methods that do not need the request
    // -----------------------------------------------------------------------

    #[test]
    fn test_get_debug_modes() {
        let recs = test_ir_http(Object::new());
        let modes = block_on(recs.call("_get_debug_modes", &[], &Object::new())).unwrap();
        let modes = ret_value(modes).unwrap();
        let mode_names: Vec<String> = modes
            .as_array()
            .expect("a list of modes")
            .iter()
            .map(|mode| mode.as_str().expect("a mode name").to_string())
            .collect();
        assert_eq!(
            mode_names,
            vec!["".to_string(), "1".to_string(), "assets".to_string(), "tests".to_string()]
        );
    }

    #[test]
    fn test_color_scheme() {
        let recs = test_ir_http(Object::new());
        let scheme = block_on(recs.call("color_scheme", &[], &Object::new())).unwrap();
        assert_eq!(ret_value(scheme).unwrap().as_str(), Some("light"));
    }

    #[test]
    fn test_lazy_session_info() {
        let recs = test_ir_http(vals! {"test_ret_search_count": 3});
        let info = block_on(recs.call("lazy_session_info", &[], &Object::new())).unwrap();
        assert_eq!(ret_value(info).unwrap().get("is_demo").and_then(Value::as_bool), Some(true));

        let recs = test_ir_http(vals! {"test_ret_search_count": 0});
        let info = block_on(recs.call("lazy_session_info", &[], &Object::new())).unwrap();
        assert_eq!(ret_value(info).unwrap().get("is_demo").and_then(Value::as_bool), Some(false));
    }

    #[test]
    fn test_webclient_rendering_context() {
        // `session_info` needs the request (it panics outside of one): stand
        // in for it, the real `color_scheme` runs.
        let recs = test_ir_http_overrides(
            vals! {"test_ret_session_info": v!({"uid": 5})},
            &[("session_info", test_stub)],
        );
        let context = block_on(recs.call("webclient_rendering_context", &[], &Object::new())).unwrap();
        let context = ret_value(context).unwrap();
        assert_eq!(context.get("color_scheme").and_then(Value::as_str), Some("light"));
        assert_eq!(context.get("session_info").and_then(|v| v.get("uid")).and_then(Value::as_i64), Some(5));
    }

    #[test]
    fn test_get_currencies() {
        let recs = test_ir_http(vals! {"test_ret_get_all_currencies": v!({"EUR": v!({"symbol": "\u{20ac}"})})});
        let currencies = block_on(recs.call("get_currencies", &[], &Object::new())).unwrap();
        let currencies = ret_value(currencies).unwrap();
        assert_eq!(
            currencies.get("EUR").and_then(|v| v.get("symbol")).and_then(Value::as_str),
            Some("\u{20ac}")
        );
    }

    // -----------------------------------------------------------------------
    // session_info (web/tests/test_session_info.py, the no-database parts)
    // -----------------------------------------------------------------------

    #[test]
    fn test_session_info_public_keys() {
        let recs = test_ir_http(vals! {
            "test_ret__is_internal": false,
            "test_ret__is_public": true,
            "test_ret_has_group": false,
            "test_ret__get_cached_web_translations_hash": "",
            "test_ret_get_all_currencies": v!({"EUR": v!({"symbol": "\u{20ac}"})}),
            "test_ret_get_view_info": v!({"activity": v!({"type": "string"})}),
            "test_ret__res_users_settings_format": v!({"insufficient_disk_space": false}),
            "test_params": v!({
                "database.secret": "test-database-secret",
                "web.base.url": "http://localhost:8069",
                "web.quick_login": true,
                "base.session_check_device": false,
            }),
        });
        block_on(prime_user(&recs));
        let request = session_request(None, None);
        let info = block_on(session_info_dict(&recs, &request, user_context())).unwrap();

        // the keys of the dict, in the order of the Python literal
        let keys: Vec<&str> = match &info {
            Value::Object(map) => map.keys().map(String::as_str).collect(),
            _ => panic!("session_info is not a dict"),
        };
        assert_eq!(
            keys,
            vec![
                "uid",
                "device_salt",
                "is_system",
                "is_admin",
                "is_public",
                "is_internal_user",
                "is_regular_user",
                "user_context",
                "db",
                "registry_hash",
                "user_settings",
                "server_version",
                "server_version_info",
                "support_url",
                "name",
                "username",
                "quick_login",
                "partner_write_date",
                "partner_display_name",
                "partner_id",
                "web.base.url",
                "active_ids_limit",
                "profile_session",
                "profile_collectors",
                "profile_params",
                "max_file_upload_size",
                "home_action_id",
                "currencies",
                "bundle_params",
                "translation_hash",
                "test_mode",
                "view_info",
                "groups",
            ]
        );

        // the anonymous session: no uid, no companies, no debug modes
        assert!(info.get("uid").map(Value::is_null).unwrap());
        assert_eq!(info.get("is_public").and_then(Value::as_bool), Some(true));
        assert_eq!(info.get("is_internal_user").and_then(Value::as_bool), Some(false));
        for key in ["is_system", "is_admin", "is_regular_user"] {
            assert_eq!(info.get(key).and_then(Value::as_bool), Some(false), "{key}");
        }
        assert!(info.get("user_companies").is_none());
        assert_eq!(info.get("db").and_then(Value::as_str), Some("test_db"));
        assert_eq!(info.get("server_version").and_then(Value::as_str), Some("20.0+e-20261219"));
        assert_eq!(
            info.get("server_version_info").and_then(|v| v.idx(0)).and_then(Value::as_i64),
            Some(20)
        );
        assert_eq!(info.get("support_url").and_then(Value::as_str), Some("https://www.odoo.com/buy"));
        assert_eq!(info.get("name").and_then(Value::as_str), Some("Mitchel Admin"));
        assert_eq!(info.get("username").and_then(Value::as_str), Some("admin"));
        assert_eq!(info.get("partner_write_date").and_then(Value::as_str), Some("2026-01-15 08:30:00"));
        assert_eq!(info.get("partner_display_name").and_then(Value::as_str), Some("Mitchel Admin"));
        assert!(info.get("partner_id").map(Value::is_null).unwrap());
        assert_eq!(info.get("web.base.url").and_then(Value::as_str), Some("http://localhost:8069"));
        // `web.active_ids_limit` is not configured: `or 20000`
        assert_eq!(info.get("active_ids_limit").and_then(Value::as_i64), Some(20000));
        // `DEFAULT_MAX_CONTENT_LENGTH` (128MiB)
        assert_eq!(info.get("max_file_upload_size").and_then(Value::as_i64), Some(128 * 1024 * 1024));
        assert!(info.get("home_action_id").map(Value::is_null).unwrap());
        assert_eq!(info.get("quick_login").and_then(Value::as_bool), Some(true));
        assert_eq!(
            info.get("bundle_params").and_then(|v| v.get("lang")).and_then(Value::as_str),
            Some("en_US")
        );
        assert!(info.get("bundle_params").map(|v| v.get("debug").is_none()).unwrap());
        // the translations ormcache was cold: no hash (test_session_info.py)
        assert_eq!(info.get("translation_hash").and_then(Value::as_str), Some(""));
        assert_eq!(info.get("test_mode").and_then(Value::as_bool), Some(false));
        // `user_context` is the context of the user
        assert_eq!(info.get("user_context").and_then(|v| v.get("lang")).and_then(Value::as_str), Some("en_US"));
        assert_eq!(
            info.get("groups").and_then(|v| v.get("base.group_allow_export")).and_then(Value::as_bool),
            Some(false)
        );
        // `user_settings` is the formatted settings of the user
        assert_eq!(
            info.get("user_settings")
                .and_then(|v| v.get("insufficient_disk_space"))
                .and_then(Value::as_bool),
            Some(false)
        );
        // the currencies
        assert_eq!(
            info.get("currencies").and_then(|v| v.get("EUR")).and_then(|v| v.get("symbol")).and_then(Value::as_str),
            Some("\u{20ac}")
        );
        // the registry hash is a hex sha256 (hmac of the registry sequence)
        let registry_hash = info.get("registry_hash").and_then(Value::as_str).expect("registry_hash");
        assert_eq!(registry_hash.len(), 64, "hex sha256: {registry_hash}");
    }

    #[test]
    fn test_session_info_debug_modes() {
        let recs = test_ir_http(internal_user_context());
        block_on(async {
            prime_user(&recs).await;
            prime_companies(&recs).await;
        });

        // a debug mode of the session lands in `bundle_params`
        let request = session_request(Some(5), Some("tests"));
        let info = block_on(session_info_dict(&recs, &request, user_context())).unwrap();
        assert_eq!(
            info.get("bundle_params").and_then(|v| v.get("debug")).and_then(Value::as_str),
            Some("tests")
        );

        // several modes are kept as stored in the session
        let request = session_request(Some(5), Some("assets,tests"));
        let info = block_on(session_info_dict(&recs, &request, user_context())).unwrap();
        assert_eq!(
            info.get("bundle_params").and_then(|v| v.get("debug")).and_then(Value::as_str),
            Some("assets,tests")
        );

        // a falsy debug string adds no key (`if request.session.debug:`)
        let request = session_request(Some(5), Some(""));
        let info = block_on(session_info_dict(&recs, &request, user_context())).unwrap();
        assert!(info.get("bundle_params").map(|v| v.get("debug").is_none()).unwrap());
    }

    #[test]
    fn test_session_info_internal_user_companies() {
        let recs = test_ir_http(internal_user_context());
        block_on(async {
            prime_user(&recs).await;
            prime_companies(&recs).await;
        });

        // the device salt is read when the device check is on and the session
        // has a user
        let mut request = session_request(Some(5), None);
        request.device_salt = v!("salt42");
        let info = block_on(session_info_dict(&recs, &request, user_context())).unwrap();

        assert_eq!(info.get("uid").and_then(Value::as_i64), Some(5));
        assert_eq!(info.get("is_internal_user").and_then(Value::as_bool), Some(true));
        for key in ["is_system", "is_admin", "is_regular_user"] {
            assert_eq!(info.get(key).and_then(Value::as_bool), Some(true), "{key}");
        }
        // the device check is off in the fixture: the salt stays falsy
        assert_eq!(info.get("device_salt").and_then(Value::as_bool), Some(false));
        assert_eq!(
            info.get("groups").and_then(|v| v.get("base.group_allow_export")).and_then(Value::as_bool),
            Some(true)
        );

        // the user_companies structure of test_session_info.py
        let user_companies = info.get("user_companies").expect("user_companies");
        assert_eq!(
            user_companies.get("current_company").and_then(Value::as_i64),
            Some(1),
            "current_company should be default_company"
        );
        let allowed = obj(user_companies.get("allowed_companies").expect("allowed_companies"));
        assert_eq!(allowed.keys().map(String::as_str).collect::<Vec<_>>(), vec!["1", "4", "3", "6"]);
        let disallowed = obj(
            user_companies
                .get("disallowed_ancestor_companies")
                .expect("disallowed_ancestor_companies"),
        );
        assert_eq!(disallowed.keys().map(String::as_str).collect::<Vec<_>>(), vec!["2", "5"]);

        // an allowed company: its children, restricted to the hierarchy of
        // the user companies
        let company_c = allowed.get("3").expect("company 3");
        assert_eq!(company_c.get("id").and_then(Value::as_i64), Some(3));
        assert_eq!(company_c.get("name").and_then(Value::as_str), Some("C"));
        assert_eq!(company_c.get("sequence").and_then(Value::as_i64), Some(3));
        assert_eq!(
            company_c.get("child_ids").and_then(Value::to_ids),
            Some(vec![5]),
            "C Branch is a child of C and in the hierarchy"
        );
        assert!(company_c.get("parent_id").map(Value::is_null).unwrap());
        assert_eq!(company_c.get("currency_id").and_then(Value::as_i64), Some(1));

        // a branch company keeps its parent
        let company_b_branch = allowed.get("4").expect("company 4");
        assert_eq!(company_b_branch.get("parent_id").and_then(Value::as_i64), Some(2));
        assert_eq!(company_b_branch.get("name").and_then(Value::as_str), Some("B Branch"));
        assert!(company_b_branch.get("child_ids").and_then(Value::to_ids).unwrap_or_default().is_empty());

        // the disallowed ancestor companies have no currency_id key
        let company_b = disallowed.get("2").expect("company 2");
        assert_eq!(company_b.get("name").and_then(Value::as_str), Some("B"));
        assert_eq!(
            company_b.get("child_ids").and_then(Value::to_ids),
            Some(vec![4]),
            "B Branch is a child of B and in the hierarchy"
        );
        assert!(company_b.get("currency_id").is_none());

        // the `show_effect` flag of the internal-user branch
        assert_eq!(info.get("show_effect").and_then(Value::as_bool), Some(true));
    }

    #[test]
    fn test_session_info_device_salt() {
        // `base.session_check_device` on and a logged-in session: the salt
        // of the request lands in the dict
        let mut context = internal_user_context();
        if let Some(Value::Object(params)) = context.get_mut("test_params") {
            params.insert("base.session_check_device".to_string(), v!(true));
        }
        let recs = test_ir_http(context);
        block_on(async {
            prime_user(&recs).await;
            prime_companies(&recs).await;
        });
        let mut request = session_request(Some(5), None);
        request.device_salt = v!("salt42");
        let info = block_on(session_info_dict(&recs, &request, user_context())).unwrap();
        assert_eq!(info.get("device_salt").and_then(Value::as_str), Some("salt42"));

        // no session user: the salt stays falsy
        let request = session_request(None, None);
        let info = block_on(session_info_dict(&recs, &request, user_context())).unwrap();
        assert_eq!(info.get("device_salt").and_then(Value::as_bool), Some(false));
    }

    #[test]
    fn test_session_info_active_ids_limit() {
        let mut context = internal_user_context();
        if let Some(Value::Object(params)) = context.get_mut("test_params") {
            params.insert("web.active_ids_limit".to_string(), v!(5000));
        }
        let recs = test_ir_http(context);
        block_on(async {
            prime_user(&recs).await;
            prime_companies(&recs).await;
        });
        let request = session_request(Some(5), None);
        let info = block_on(session_info_dict(&recs, &request, user_context())).unwrap();
        assert_eq!(info.get("active_ids_limit").and_then(Value::as_i64), Some(5000));
    }

    // -----------------------------------------------------------------------
    // get_frontend_session_info
    // -----------------------------------------------------------------------

    #[test]
    fn test_frontend_session_info() {
        let recs = test_ir_http(vals! {
            "test_ret__is_internal": false,
            "test_ret__is_public": true,
            "test_ret_get_all_currencies": v!({"EUR": v!({"symbol": "\u{20ac}"})}),
            "test_params": v!({
                "database.secret": "test-database-secret",
                "base_setup.show_effect": false,
                "web.quick_login": true,
            }),
        });
        block_on(prime_user(&recs));

        // an anonymous frontend request
        let request = session_request(None, None);
        let info = block_on(frontend_session_info_dict(&recs, &request)).unwrap();
        let keys: Vec<&str> = match &info {
            Value::Object(map) => map.keys().map(String::as_str).collect(),
            _ => panic!("frontend session info is not a dict"),
        };
        assert_eq!(
            keys,
            vec![
                "is_admin",
                "is_system",
                "is_public",
                "is_internal_user",
                "is_website_user",
                "uid",
                "registry_hash",
                "is_frontend",
                "profile_session",
                "profile_collectors",
                "profile_params",
                "show_effect",
                "currencies",
                "quick_login",
                "bundle_params",
                "server_version",
                "server_version_info",
                "test_mode",
            ]
        );
        assert!(info.get("uid").map(Value::is_null).unwrap());
        assert_eq!(info.get("is_frontend").and_then(Value::as_bool), Some(true));
        // `is_website_user` is `user._is_public() if session_uid else False`
        assert_eq!(info.get("is_website_user").and_then(Value::as_bool), Some(false));
        assert_eq!(info.get("is_public").and_then(Value::as_bool), Some(true));
        assert_eq!(info.get("show_effect").and_then(Value::as_bool), Some(false));
        assert_eq!(info.get("quick_login").and_then(Value::as_bool), Some(true));
        assert_eq!(
            info.get("bundle_params").and_then(|v| v.get("lang")).and_then(Value::as_str),
            Some("fr_FR"),
            "the frontend reads the lang of the session context"
        );
        assert!(info.get("bundle_params").map(|v| v.get("debug").is_none()).unwrap());

        // a logged-in session with debug modes
        let request = session_request(Some(5), Some("tests"));
        let info = block_on(frontend_session_info_dict(&recs, &request)).unwrap();
        assert_eq!(info.get("uid").and_then(Value::as_i64), Some(5));
        assert_eq!(info.get("is_website_user").and_then(Value::as_bool), Some(true));
        assert_eq!(
            info.get("bundle_params").and_then(|v| v.get("debug")).and_then(Value::as_str),
            Some("tests")
        );
    }

    // -----------------------------------------------------------------------
    // The request-bound methods
    // -----------------------------------------------------------------------

    #[test]
    fn test_session_info_needs_a_request() {
        // `session_info` and `get_frontend_session_info` read the global
        // request (`odoo_http::root::request()`): outside of a request they
        // panic, like reading `odoo.http.request` outside of a worker thread.
        let recs = test_ir_http(Object::new());
        let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            block_on(recs.call("session_info", &[], &Object::new()))
        }));
        assert!(error.is_err(), "session_info needs a bound request");
        let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            block_on(recs.call("get_frontend_session_info", &[], &Object::new()))
        }));
        assert!(error.is_err(), "get_frontend_session_info needs a bound request");
    }
}
