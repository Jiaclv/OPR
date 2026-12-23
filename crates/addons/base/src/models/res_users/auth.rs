//! Port of `odoo/addons/base/models/res_users.py` -- the `ResUsers` methods
//! about passwords, authentication, login and the session token (the `def`s
//! at lines 279-434, 856-878, 880-1081, 958-999, 1001-1060, 1138-1179,
//! 1259, 1324-1454 that belong to unit base-res-users).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_tools::sql::{SQL, SqlArg};
use odoo_tools::date_utils::all_timezones;

use super::check_identity::{
    check_identity, request_cookie_tz, request_ip, request_session_sid, session_set_session_token,
    DEFAULT_LANG, request_best_lang,
};
use super::crypt_context::{
    legacy_session_token_hash_compute, session_token_hash_compute, CryptContext, MIN_ROUNDS,
};

/// `_logger = logging.getLogger(__name__)` -- the port emits through
/// `odoo::logging::Logger` (the `log` facade macros are not a dependency of
/// this unit); the logger name is the Python one.
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.res_users")
}

/// The `Ret` of an internal call as a plain `Value` (`None` becomes `null`).
pub(super) async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!(
            "{}.{} returned a recordset where a value was expected",
            recs.model_name(),
            method,
        ))),
    }
}

/// The `try:` body of `authenticate` (res_users.py:943-950): guess and set
/// `web.base.url` from the base location of the user agent.
async fn update_base_url(icp: &Records, base: &str) -> OdooResult<()> {
    if call_value(icp, "get_bool", &[v!("web.base.url.freeze")], &Object::new())
        .await?
        .is_truthy()
    {
        return Ok(());
    }
    icp.call("set_str", &[v!("web.base.url"), v!(base)], &Object::new()).await?;
    _logger().info(format!("web.base.url set to {base}"));
    Ok(())
}

/// `id in self._ids` -- whether the integer id is one of the record's.
pub(super) fn has_db_id(recs: &Records, uid: i64) -> bool {
    recs.ids().iter().any(|id| matches!(id, Id::Db(i) if *i == uid))
}

/// `any(self._ids)` -- Python truthiness of the ids (`id 0` is falsy, like
/// the `NewId`s).
pub(super) fn any_id_truthy(recs: &Records) -> bool {
    recs.ids().iter().any(|id| match id {
        Id::Db(i) => *i != 0,
        Id::New(_) => false,
    })
}

// ---------------------------------------------------------------------------
// Password encryption (res_users.py:279-308, 1329-1347)
// ---------------------------------------------------------------------------

method! {
    /// `init()` (res_users.py:279): allow setting plaintext passwords via SQL
    /// and have them automatically encrypted at startup: look for passwords
    /// which don't match the "extended" MCF and pass those through passlib.
    pub(super) async fn init(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let cr = recs.env().cr();
        cr.execute(
            r#"
        SELECT id, password FROM res_users
        WHERE password IS NOT NULL
          AND password !~ '^\$[^$]+\$[^$]+\$.'
        "#,
            &[],
        )
        .await?;
        if cr.rowcount().await > 0 {
            let res_users = recs.sudo(true);
            for row in cr.fetchall().await? {
                let uid = row.first().and_then(Value::to_i64).ok_or_else(|| {
                    OdooError::internal("res_users.init: a row without an id")
                })?;
                let pw = row.get(1).cloned().unwrap_or(null);
                res_users.browse(vec![Id::Db(uid)]).set("password", pw).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_password()` (res_users.py:296): the inverse of `password` --
    /// encrypt the plaintext and store the hash.
    pub(super) async fn _set_password(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ctx = crypt_context_for(recs).await?;
        for user in recs.iter() {
            let password = user.get("password").await?.to_string();
            let hashed = ctx.hash(&password)?;
            set_encrypted_password(recs, user.id()?, &hashed).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_encrypted_password(uid, pw)` (res_users.py:301): store the
    /// encrypted password of the user directly in SQL.
    pub(super) async fn _set_encrypted_password(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let uid: i64 = p.get("uid", 0)?;
        let pw: String = p.get("pw", String::new())?;
        p.done()?;
        set_encrypted_password(recs, Id::Db(uid), &pw).await?;
        Ok(Ret::None)
    }
}

/// The body of `_set_encrypted_password`, shared with `_check_credentials`
/// (which passes the id of `self.env.user`).
async fn set_encrypted_password(recs: &Records, uid: Id, pw: &str) -> OdooResult<()> {
    // res_users.py:302: assert self._crypt_context().identify(pw) != 'plaintext'
    let ctx = crypt_context_for(recs).await?;
    if ctx.identify(pw) == Some("plaintext") {
        return Err(OdooError::internal(
            "assertion failed: crypt_context().identify(pw) != 'plaintext'",
        ));
    }
    let cr = recs.env().cr();
    cr.execute(
        "UPDATE res_users SET password=%s WHERE id=%s",
        &[Value::from(pw), uid.to_value()],
    )
    .await?;
    recs.browse(vec![uid])
        .invalidate_recordset(Some(&["password"]), true)
        .await?;
    Ok(())
}

method! {
    /// `_crypt_context()` (res_users.py:1329): the passlib CryptContext used
    /// to encrypt and verify passwords. The work factor of the default KDF
    /// can be configured using the ``password.hashing.rounds`` ICP.
    ///
    /// Internal callers use [`crypt_context_for`] directly (a `CryptContext`
    /// is not a `Value`); the registered form returns a descriptor of the
    /// context configuration (see the unit status file).
    pub(super) async fn _crypt_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ctx = crypt_context_for(recs).await?;
        Ok(Ret::Value(v!({
            "schemes": Value::from_vec(ctx.schemes().into_iter()),
            "pbkdf2_sha512__rounds": ctx.pbkdf2_sha512_rounds() as i64,
        })))
    }
}

/// The `CryptContext` of `_crypt_context` (res_users.py:1338):
/// `CryptContext(['pbkdf2_sha512', 'plaintext'], deprecated=['auto'],
/// pbkdf2_sha512__rounds=max(MIN_ROUNDS, cfg.get_int('password.hashing.rounds')))`.
pub(super) async fn crypt_context_for(recs: &Records) -> OdooResult<CryptContext> {
    let cfg = recs.sudo(true).model("ir.config_parameter");
    let rounds = call_value(
        &cfg,
        "get_int",
        &[v!("password.hashing.rounds")],
        &Object::new(),
    )
    .await?
    .to_i64()
    .unwrap_or(0);
    CryptContext::auto_deprecated(&["pbkdf2_sha512", "plaintext"], MIN_ROUNDS.max(rounds as u32))
}

// ---------------------------------------------------------------------------
// Authentication (res_users.py:310-410, 880-954, 958-970)
// ---------------------------------------------------------------------------

method! {
    /// `_rpc_api_keys_only()` (res_users.py:310): to be overridden if RPC
    /// access needs to be restricted to API keys, e.g. for 2FA.
    pub(super) async fn _rpc_api_keys_only(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_get_auth_methods()` (res_users.py:314): a list of authentication
    /// methods available to the user.
    pub(super) async fn _get_auth_methods(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let mut auth_methods: Vec<Value> = Vec::new();
        // if mfa_type := self._mfa_type(): auth_methods.append(mfa_type)
        let mfa_type = call_value(recs, "_mfa_type", &[], &Object::new()).await?;
        if mfa_type.is_truthy() {
            auth_methods.push(mfa_type);
        }
        auth_methods.push(v!("password"));
        Ok(Ret::Value(Value::from_vec(auth_methods)))
    }
}

method! {
    /// `_check_credentials(credential, env)` (res_users.py:323): validates the
    /// current user's password; override to plug additional authentication
    /// methods. Returns the ``auth_info`` dictionary.
    pub(super) async fn _check_credentials(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let credential: Object = p.get("credential", Object::new())?;
        let env: Object = p.get("env", Object::new())?;
        p.done()?;

        // if not (credential['type'] == 'password' and credential.get('password')):
        //     raise AccessDenied()
        let is_password = credential.get("type").and_then(Value::as_str) == Some("password")
            && credential.get("password").map(Value::is_truthy).unwrap_or(false);
        if !is_password {
            return Err(OdooError::access_denied());
        }

        // env = env or {}
        let env = Object::from_value(&Value::Object(env))?;
        let interactive = env.get("interactive").map(Value::is_truthy).unwrap_or(true);

        if interactive || !rpc_api_keys_only(recs).await? {
            if !env.contains_key("interactive") {
                _logger().warning(
                    "_check_credentials without 'interactive' env key, assuming interactive login. \
                    Check calls and overrides to ensure the 'interactive' key is properly set in \
                    all _check_credentials environments",
                );
            }

            let env_user = recs.env().user();
            let user_id = env_user.id()?.to_value();
            let cr = recs.env().cr();
            cr.execute(
                "SELECT COALESCE(password, '') FROM res_users WHERE id=%s",
                &[user_id.clone()],
            )
            .await?;
            let hashed = cr
                .fetchone()
                .await?
                .and_then(|mut row| (!row.is_empty()).then(|| row.remove(0)))
                .unwrap_or_else(|| v!(""))
                .to_string();
            let password = credential.get("password").map(Value::to_string).unwrap_or_default();
            let (valid, replacement) = crypt_context_for(recs).await?.verify_and_update(&password, &hashed)?;
            if let Some(replacement) = replacement {
                set_encrypted_password(recs, env_user.id()?, &replacement).await?;
                // if request and self == self.env.user: update the session token
                // so the user does not get logged out
                if have_request() && *recs == recs.env().user() {
                    recs.env().flush_all().await?;
                    recs.env().transaction().invalidate_ormcache("default");
                    let sid = request_session_sid();
                    let new_token = call_value(
                        &recs.env().user(),
                        "_compute_session_token",
                        &[v!(sid)],
                        &Object::new(),
                    )
                    .await?;
                    session_set_session_token(&new_token);
                }
            }

            if valid {
                return Ok(Ret::Value(v!({
                    "uid": user_id,
                    "auth_method": "password",
                    "mfa": "default",
                })));
            }
        }

        if !interactive {
            // 'rpc' scope does not really exist, we basically require a global key
            let key = credential.get("password").cloned().unwrap_or(null);
            let apikey_uid = call_value(
                &recs.model("res.users.apikeys"),
                "_check_credentials",
                &[],
                &vals! {"scope": "rpc", "key": key},
            )
            .await?;
            if apikey_uid.py_eq(&Value::from(recs.env().uid())) {
                return Ok(Ret::Value(v!({
                    "uid": recs.env().uid(),
                    "auth_method": "apikey",
                    "mfa": "default",
                })));
            }

            if rpc_api_keys_only(recs).await? {
                _logger().info(
                    "Invalid API key or password-based authentication attempted for a non-interactive (API) \
                    context that requires API key authentication only.",
                );
            }
        }

        Err(OdooError::access_denied())
    }
}

/// `self.env.user._rpc_api_keys_only()` (res_users.py:364).
async fn rpc_api_keys_only(recs: &Records) -> OdooResult<bool> {
    Ok(call_value(&recs.env().user(), "_rpc_api_keys_only", &[], &Object::new())
        .await?
        .is_truthy())
}

/// `odoo.http.request` -- see [`super::check_identity`].
pub(super) fn have_request() -> bool {
    super::check_identity::have_request()
}

method! {
    /// `_login(credential, user_agent_env)` (res_users.py:880): find the user
    /// of the credentials, check them and update the last login.
    pub(super) async fn _login(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let credential: Object = p.get("credential", Object::new())?;
        let user_agent_env: Object = p.get("user_agent_env", Object::new())?;
        p.done()?;
        let login = credential.get("login").and_then(Value::as_str).unwrap_or_default().to_string();
        let ip = request_ip();

        // with self._assert_can_auth(user=login): ...  (res_users.py:884)
        assert_can_auth(recs, Some(v!(login.clone()))).await?;
        let attempt = login_body(recs, &credential, &user_agent_env, &login).await;
        match attempt {
            Ok(auth_info) => {
                assert_can_auth_exit(recs, false);
                _logger().info(format!("Login successful for login:{login} from {ip}"));
                Ok(Ret::Value(auth_info))
            }
            // except AccessDenied: _logger.info("Login failed ..."); raise
            Err(err) => {
                let denied = err.exception_type() == "AccessDenied";
                assert_can_auth_exit(recs, denied);
                if denied {
                    _logger().info(format!("Login failed for login:{login} from {ip}"));
                }
                Err(err)
            }
        }
    }
}

/// The guarded body of `_login` (res_users.py:885-900).
async fn login_body(recs: &Records, credential: &Object, user_agent_env: &Object, login: &str) -> OdooResult<Value> {
    let order = call_value(recs, "_get_login_order", &[], &Object::new())
        .await?
        .to_string();
    let domain = call_value(recs, "_get_login_domain", &[v!(login)], &Object::new()).await?;
    let user = recs.sudo(true).search(&domain, 0, Some(1), Some(&order)).await?;
    if user.is_empty() {
        return Err(OdooError::access_denied());
    }
    // user = user.with_user(user).sudo()
    let uid = match user.id()? {
        Id::Db(uid) => uid,
        Id::New(_) => return Err(OdooError::access_denied()),
    };
    let user = user.with_user(uid).sudo(true);
    let auth_info = call_value(
        &user,
        "_check_credentials",
        &[Value::Object(credential.clone()), Value::Object(user_agent_env.clone())],
        &Object::new(),
    )
    .await?;

    // res_users.py:892: the browser-reported timezone, resolved to the
    // canonical zone name. The port keeps the reported name when it is a
    // known timezone (no chrono-tz here to resolve the deprecated aliases --
    // see the unit status file).
    let mut tz: Option<String> = None;
    if let Some(browser_tz) = request_cookie_tz().await {
        if all_timezones().iter().any(|name| name == &browser_tz) {
            tz = Some(browser_tz);
        }
    }
    let tz_known = tz.is_some();
    let user_tz = user.get("tz").await?;
    let login_date = user.get("login_date").await?;
    if tz_known
        && (!user_tz.is_truthy() || !login_date.is_truthy())
        && user_tz.as_str() != tz.as_deref()
    {
        // first login or missing tz -> set tz to browser tz
        user.set("tz", tz.unwrap_or_default()).await?;
    }
    user.call("_update_last_login", &[], &Object::new()).await?;
    Ok(auth_info)
}

method! {
    /// `authenticate(credential, user_agent_env)` (res_users.py:923): verifies
    /// and returns the ``auth_info`` of the given credentials.
    pub(super) async fn authenticate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let credential: Object = p.get("credential", Object::new())?;
        let user_agent_env: Object = p.get("user_agent_env", Object::new())?;
        p.done()?;
        let auth_info = call_value(
            recs,
            "_login",
            &[Value::Object(credential), Value::Object(user_agent_env.clone())],
            &Object::new(),
        )
        .await?;
        if user_agent_env.get("base_location").map(Value::is_truthy).unwrap_or(false) {
            let uid = auth_info.get("uid").and_then(Value::to_i64).ok_or_else(|| {
                OdooError::internal("authenticate: the auth_info has no uid")
            })?;
            // env = self.env(user=auth_info['uid'])
            let env = recs.env().derived(Some(uid), None, None)?;
            if call_value(&env.user(), "has_group", &[v!("base.group_system")], &Object::new())
                .await?
                .is_truthy()
            {
                // Successfully logged in as system user! Attempt to guess the
                // web base url...
                let base = user_agent_env.get("base_location").map(Value::to_string).unwrap_or_default();
                let icp = env.model("ir.config_parameter");
                if update_base_url(&icp, &base).await.is_err() {
                    // except Exception: _logger.exception(...)
                    _logger().error("Failed to update web.base.url configuration parameter");
                }
            }
        }
        Ok(Ret::Value(auth_info))
    }
}

method! {
    /// `_after_session_login()` (res_users.py:953): hook called after the
    /// user's HTTP session is fully authenticated.
    pub(super) async fn _after_session_login(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_check_uid_passwd(uid, passwd)` (res_users.py:958): verifies that the
    /// given (uid, password) is authorized and raises an exception if it is
    /// not.
    pub(super) async fn _check_uid_passwd(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let uid: i64 = p.get("uid", 0)?;
        let passwd: String = p.get("passwd", String::new())?;
        p.done()?;
        if passwd.is_empty() {
            // empty passwords disallowed for obvious security reasons
            return Err(OdooError::access_denied());
        }

        // with self._assert_can_auth(user=uid): ...
        assert_can_auth(recs, Some(v!(uid))).await?;
        let user = recs.with_user(uid).env().user();
        let attempt: OdooResult<Value> = async {
            if !user.get("active").await?.is_truthy() {
                return Err(OdooError::access_denied());
            }
            let login = user.get("login").await?.to_string();
            let credential = vals! {"login": login, "password": passwd, "type": "password"};
            call_value(
                &user,
                "_check_credentials",
                &[Value::Object(credential), v!({"interactive": false})],
                &Object::new(),
            )
            .await
        }
        .await;
        // Python: `except AccessDenied:` counts the failure, any other error passes through
        assert_can_auth_exit(recs, matches!(attempt, Err(OdooError::AccessDenied(_))));
        attempt?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The login-cooldown context manager (res_users.py:1350-1442)
// ---------------------------------------------------------------------------

/// The `__enter__` of the `_assert_can_auth` context manager
/// (res_users.py:1350): raise when the source address is on login cooldown.
/// Without a request, Python yields immediately.
pub(crate) async fn assert_can_auth(recs: &Records, user: Option<Value>) -> OdooResult<()> {
    // needs request for remote address
    if !have_request() {
        return Ok(());
    }
    let registry = recs.env().registry();
    let source = super::check_identity::request_remote_addr();
    let odoo_orm::registry::LoginFailures { failures, previous } = registry.login_failures(&source);
    let cooldown = recs.call("_on_login_cooldown", &[Value::Int(failures), Value::Datetime(previous)], &Object::new()).await?;
    let cooldown = match cooldown {
        Ret::Value(value) => value.is_truthy(),
        _ => false,
    };
    if cooldown {
        let user = user.map(|user| user.to_string()).unwrap_or_else(|| "?".to_string());
        log::warn!(
            "Login attempt ignored for {source} (user {user:?}) on {}: {failures} failures since last success, last failure at {previous}. \
             You can configure the number of login failures before a user is put on cooldown as well as the duration \
             in the System Parameters. Disable this feature by setting \"base.login_cooldown_after\" to 0.",
            recs.env().cr().dbname()
        );
        // Python: if ipaddress.ip_address(source).is_private
        if is_private_address(&source) {
            log::warn!(
                "The rate-limited IP address {source} is classified as private and *might* be a proxy. \
                 If your Odoo is behind a proxy, it may be mis-configured. Check that you are running Odoo \
                 in Proxy Mode and that the proxy is properly configured, see \
                 https://www.odoo.com/documentation/latest/administration/install/deploy.html#https for details."
            );
        }
        // Python: raise AccessDenied(_("Too many login failures, please wait a bit before trying again."))
        return Err(OdooError::AccessDenied("Too many login failures, please wait a bit before trying again.".to_string()));
    }
    Ok(())
}

/// `ipaddress.ip_address(source).is_private` (res_users.py:1398): the
/// private / loopback / link-local ranges of both address families.
fn is_private_address(source: &str) -> bool {
    match source.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(address)) => address.is_private() || address.is_loopback() || address.is_link_local(),
        Ok(std::net::IpAddr::V6(address)) => address.is_unique_local() || address.is_unicast_link_local() || address.is_loopback(),
        Err(_) => false,
    }
}

/// The `__exit__` of the context manager (res_users.py:1409-1416): record a
/// failure on `AccessDenied`, clear the cooldown on success.
pub(crate) fn assert_can_auth_exit(recs: &Records, denied: bool) {
    if !have_request() {
        return;
    }
    let registry = recs.env().registry();
    let source = super::check_identity::request_remote_addr();
    if denied {
        registry.record_login_failure(&source);
    } else {
        registry.clear_login_failures(&source);
    }
}

method! {
    /// `_on_login_cooldown(failures, previous)` (res_users.py:1418): decides
    /// whether the user trying to log in is currently "on cooldown".
    pub(super) async fn _on_login_cooldown(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let failures: i64 = p.get("failures", 0)?;
        let previous: Value = p.get("previous", null)?;
        p.done()?;
        let cfg = recs.sudo(true).model("ir.config_parameter");
        let min_failures = call_value(&cfg, "get_int", &[v!("base.login_cooldown_after")], &vals! {"default": 5})
            .await?
            .to_i64()
            .unwrap_or(5);
        if min_failures == 0 {
            return Ok(Ret::Value(Value::Bool(false)));
        }

        let delay = call_value(&cfg, "get_int", &[v!("base.login_cooldown_duration")], &vals! {"default": 0})
            .await?
            .to_i64()
            .unwrap_or(0);
        let delay = if delay == 0 { 60 } else { delay };
        // (datetime.datetime.now() - previous) < datetime.timedelta(seconds=delay)
        let previous = previous.as_datetime();
        let on_cooldown = match previous {
            Some(previous) => {
                let now = chrono::Local::now().naive_local();
                failures >= min_failures && (now - previous) < chrono::Duration::seconds(delay)
            }
            None => failures >= min_failures,
        };
        Ok(Ret::Value(Value::from(on_cooldown)))
    }
}

// ---------------------------------------------------------------------------
// MFA hooks (res_users.py:1444-1454)
// ---------------------------------------------------------------------------

method! {
    /// `_register_hook()` (res_users.py:1444): warn when an installed module
    /// still defines the renamed `check_credentials`.
    pub(super) async fn _register_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.class().method_chain("check_credentials").is_some() {
            _logger().warning(
                "The check_credentials method of res.users has been renamed _check_credentials. One of your installed modules defines one, but it will not be called anymore.",
            );
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_mfa_type()` (res_users.py:1448): if an MFA method is enabled, returns
    /// its type as a string.
    pub(super) async fn _mfa_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_mfa_url()` (res_users.py:1452): if an MFA method is enabled, returns
    /// the URL for its second step.
    pub(super) async fn _mfa_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The session token (res_users.py:972-1039)
// ---------------------------------------------------------------------------

method! {
    /// `_get_session_token_fields()` (res_users.py:972): the fields the
    /// session token is computed from. Python returns a set; the port returns
    /// it sorted (the only consumer sorts again).
    pub(super) async fn _get_session_token_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!(["active", "id", "login", "password"])))
    }
}

method! {
    /// `_compute_session_token(sid)` (res_users.py:995): compute a session
    /// token given a session id and a user id.
    pub(super) async fn _compute_session_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sid: String = p.get("sid", String::new())?;
        p.done()?;
        let field_values = match session_token_get_values(recs).await? {
            Some(field_values) => field_values,
            None => return Ok(Ret::Value(Value::Bool(false))),
        };
        Ok(Ret::Value(
            session_token_hash_compute(&sid, &field_values)
                .map(Value::from)
                .unwrap_or(Value::Bool(false)),
        ))
    }
}

method! {
    /// `_legacy_session_token_hash_compute(sid)` (res_users.py:1029): the
    /// pre-20.0 session token, to recognize the old cookies.
    pub(super) async fn _legacy_session_token_hash_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sid: String = p.get("sid", String::new())?;
        p.done()?;
        let field_values = match session_token_get_values(recs).await? {
            Some(field_values) => field_values,
            None => return Ok(Ret::Value(Value::Bool(false))),
        };
        Ok(Ret::Value(
            legacy_session_token_hash_compute(&sid, &field_values)
                .map(Value::from)
                .unwrap_or(Value::Bool(false)),
        ))
    }
}

/// `_session_token_get_values()` (res_users.py:1001): the `(column, value)`
/// pairs of the session-token fields of ``self``, read in SQL.
async fn session_token_get_values(recs: &Records) -> OdooResult<Option<Vec<(String, Value)>>> {
    let sql = session_token_query_sql(recs).await?;
    let cr = recs.env().cr();
    let (code, params) = sql.sql_tuple();
    cr.execute(&code, &params).await?;
    if cr.rowcount().await != 1 {
        recs.env().transaction().invalidate_ormcache("default");
        return Ok(None);
    }
    let data_fields = cr
        .fetchone()
        .await?
        .ok_or_else(|| OdooError::internal("res.users._session_token_get_values: no row"))?;
    // create tuple with column name and value, allowing for overrides to
    // manipulate the values
    let description = cr.description().await;
    let mut pairs = Vec::with_capacity(data_fields.len());
    for (index, value) in data_fields.into_iter().enumerate() {
        let name = description
            .get(index)
            .map(|(name, _)| name.clone())
            .unwrap_or_default();
        pairs.push((name, value));
    }
    Ok(Some(pairs))
}

/// The `(column, value)` pairs of a `[name, value, ...]` argument list (the
/// registered form of the session-token hash computes takes the field values
/// as RPC values).
fn field_value_pairs(values: &[Value]) -> Vec<(String, Value)> {
    values
        .iter()
        .map(|item| {
            let name = item
                .idx(0)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let value = item.idx(1).cloned().unwrap_or(null);
            (name, value)
        })
        .collect()
}

method! {
    /// `_session_token_hash_compute(sid, field_values)` (res_users.py:1014):
    /// the session token of ``sid``, keyed with the given field values.
    pub(super) async fn _session_token_hash_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sid: String = p.get("sid", String::new())?;
        let field_values: Vec<Value> = p.get("field_values", Vec::new())?;
        p.done()?;
        let pairs = field_value_pairs(&field_values);
        Ok(Ret::Value(
            session_token_hash_compute(&sid, &pairs)
                .map(Value::from)
                .unwrap_or(Value::Bool(false)),
        ))
    }
}

/// `_get_session_token_query_params()` (res_users.py:975): the select/from/
/// joins/where/group_by parts of the session-token query, composed into the
/// final SQL of `_session_token_get_values`.
///
/// The Python method returns the parts as `SQL` objects (an override point of
/// `auth_passkey`); the port keeps it a private helper returning the rendered
/// query -- see the unit status file.
async fn session_token_query_sql(recs: &Records) -> OdooResult<SQL> {
    let fields = call_value(recs, "_get_session_token_fields", &[], &Object::new()).await?;
    let mut names: Vec<String> = fields
        .as_slice()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    names.sort();

    let table = recs.class().table();
    let mut columns = Vec::new();
    for name in &names {
        // To handle `auth_passkey_key_ids`, which we want in the
        // `_get_session_token_fields` list for the cache invalidation
        // mechanism but which we do not want here as it isn't an actual
        // column in the res_users table.
        let field = recs.class().get_field(name)?;
        if !field.ty.is_relational() {
            columns.push(SqlArg::from(SQL::identifier_sub(&table, name)?));
        }
    }
    let database_secret =
        SQL::new("SELECT value FROM ir_config_parameter WHERE key='database.secret'")?;
    let columns = SQL::new(", ")?.join(columns)?;
    let select = SQL::format(
        "(%s) as database_secret, %s",
        [SqlArg::from(database_secret), SqlArg::from(columns)],
    )?;
    let from = SQL::new(&format!("{table}"))?;
    let joins = SQL::new("")?;
    let uid = recs.id()?.to_value();
    let where_clause = SQL::format("res_users.id = %s", [SqlArg::from(uid)])?;
    let group_by = SQL::new(&format!("{table}.id"))?;

    // "SELECT %(select)s FROM %(from)s %(joins)s WHERE %(where)s GROUP BY %(group_by)s"
    SQL::format(
        "SELECT %s FROM %s %s WHERE %s GROUP BY %s",
        [
            SqlArg::from(select),
            SqlArg::from(from),
            SqlArg::from(joins),
            SqlArg::from(where_clause),
            SqlArg::from(group_by),
        ],
    )
}

// ---------------------------------------------------------------------------
// Password change (res_users.py:1042-1081, 1145-1179)
// ---------------------------------------------------------------------------

method! {
    /// `change_password(old_passwd, new_passwd)` (res_users.py:1042): change
    /// current user password. Old password must be provided explicitly to
    /// prevent hijacking an existing user session.
    pub(super) async fn change_password(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let old_passwd: String = p.get("old_passwd", String::new())?;
        let new_passwd: String = p.get("new_passwd", String::new())?;
        p.done()?;
        if old_passwd.is_empty() {
            return Err(OdooError::access_denied());
        }

        // alternatively: use identitycheck wizard?
        let login = recs.env().user().get("login").await?.to_string();
        let credential = vals! {"login": login, "password": old_passwd, "type": "password"};
        call_value(
            recs,
            "_check_credentials",
            &[Value::Object(credential), v!({"interactive": true})],
            &Object::new(),
        )
        .await?;

        // use self.env.user here, because it has uid=SUPERUSER_ID
        recs.env()
            .user()
            .call("_change_password", &[v!(new_passwd)], &Object::new())
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_change_password(new_passwd)` (res_users.py:1062).
    pub(super) async fn _change_password(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let new_passwd: String = p.get("new_passwd", String::new())?;
        p.done()?;
        let new_passwd = new_passwd.trim();
        if new_passwd.is_empty() {
            return Err(OdooError::user(
                "Setting empty passwords is not allowed for security reasons!",
            ));
        }

        log_change_password(recs, "Password").await?;

        recs.set("password", new_passwd).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_log_change_password(description)` (res_users.py:1071).
    pub(super) async fn _log_change_password(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let description: String = p.get("description", String::new())?;
        p.done()?;
        log_change_password(recs, &description).await?;
        Ok(Ret::None)
    }
}

/// The body of `_log_change_password` (res_users.py:1071): an info log of the
/// change with the current user and the source address.
async fn log_change_password(recs: &Records, description: &str) -> OdooResult<()> {
    let ip = request_ip();
    _logger().info(format!(
        "{} change for {} (#{}) by {} (#{}) from {}",
        description,
        Value::from(recs.get("login").await?.to_string()).py_repr(),
        recs.id()?.to_value(),
        Value::from(recs.env().user().get("login").await?.to_string()).py_repr(),
        recs.env().user().id()?.to_value(),
        ip,
    ));
    Ok(())
}

method! {
    /// `_deactivate_portal_user(**post)` (res_users.py:1083): try to remove
    /// the current portal user.
    pub(super) async fn _deactivate_portal_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _post = p.remaining(); // **post
        p.done()?;

        let non_portal_users = recs
            .filtered(|user| {
                Box::pin(async move { Ok(!user.get("share").await?.is_truthy()) })
            })
            .await?;
        if !non_portal_users.is_empty() {
            let names: Vec<String> = non_portal_users
                .mapped("name")
                .await?
                .iter()
                .map(Value::to_string)
                .collect();
            return Err(OdooError::access(format!(
                "Only the portal users can delete their accounts. The user(s) {} can not be deleted.",
                names.join(", "),
            )));
        }

        let ip = request_ip();

        let mut res_users_deletion_values: Vec<Value> = Vec::new();

        for user in recs.iter() {
            let uid = user.id()?.to_value();
            _logger().info(format!(
                "Account deletion asked for \"{}\" (#{}) from {}. Archive the user and remove login information.",
                user.get("login").await?.to_string(),
                uid,
                ip,
            ));
            let login = format!("__deleted_user_{}_{}", uid, time_f64());
            user.write(vals! {"login": login, "password": ""}).await?;
            user.recs("api_key_ids").await?.call("_remove", &[], &Object::new()).await?;

            res_users_deletion_values.push(Value::Object(vals! {"user_id": uid, "state": "todo"}));
        }

        // Here we try to archive the user / partner, and then add the user in
        // a deletion queue. A user can not self-deactivate.
        if recs.with_user(SUPERUSER_ID).call("action_archive", &[], &Object::new()).await.is_err() {
            // except Exception: pass
        }
        if recs.recs("partner_id").await?.call("action_archive", &[], &Object::new()).await.is_err() {
            // except Exception: pass
        }
        // Add users in the deletion queue
        recs.model("res.users.deletion")
            .call("create", &[Value::from_vec(res_users_deletion_values)], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

/// `time.time()` -- see [`super::check_identity::time_time`].
fn time_f64() -> f64 {
    super::check_identity::time_time()
}

// ---------------------------------------------------------------------------
// Password wizards (res_users.py:1138-1179)
// ---------------------------------------------------------------------------

method! {
    /// `preference_save()` (res_users.py:1138).
    pub(super) async fn preference_save(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!({"type": "ir.actions.client", "tag": "reload_context"})))
    }
}

method! {
    /// `action_change_password_wizard()` (res_users.py:1145), decorated with
    /// `@check_identity`.
    pub(super) async fn action_change_password_wizard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if let Some(action) = check_identity(recs, "action_change_password_wizard", args, kwargs).await? {
            return Ok(Ret::Value(action));
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "target": "new",
            "res_model": "change.password.wizard",
            "view_mode": "form",
            "name": "Change Password",
            "context": v!({"active_ids": Value::from_vec(recs.ids().iter().map(Id::to_value)), "active_model": "res.users"}),
        })))
    }
}

method! {
    /// `preference_change_password()` (res_users.py:1156), decorated with
    /// `@check_identity`.
    pub(super) async fn preference_change_password(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if let Some(action) = check_identity(recs, "preference_change_password", args, kwargs).await? {
            return Ok(Ret::Value(action));
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "target": "new",
            "res_model": "change.password.own",
            "view_mode": "form",
        })))
    }
}

method! {
    /// `api_key_wizard()` (res_users.py:1165), decorated with
    /// `@check_identity`.
    pub(super) async fn api_key_wizard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if let Some(action) = check_identity(recs, "api_key_wizard", args, kwargs).await? {
            return Ok(Ret::Value(action));
        }
        let make_readonly_token = recs
            .env()
            .context()
            .get("make_readonly_token")
            .map(Value::is_truthy)
            .unwrap_or(false);
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "res_model": "res.users.apikeys.description",
            "name": "Create API Key",
            "target": "new",
            "views": v!([v!([false, "form"])]),
            "context": v!({"make_readonly_token": make_readonly_token}),
        })))
    }
}

method! {
    /// `action_revoke_all_devices()` (res_users.py:1176), decorated with
    /// `@check_identity`.
    pub(super) async fn action_revoke_all_devices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if let Some(action) = check_identity(recs, "action_revoke_all_devices", args, kwargs).await? {
            return Ok(Ret::Value(action));
        }
        // self.env.user is sudo by default
        // Need sudo to bypass access error for removing the devices of portal user
        let target = if recs.id()?.to_value().py_eq(&Value::from(recs.env().uid())) {
            recs.env().user()
        } else {
            recs.clone()
        };
        target.call("_action_revoke_all_devices", &[], &Object::new()).await
    }
}

method! {
    /// `_action_revoke_all_devices()` (res_users.py:1181): revoke every
    /// session of the user but the current one.
    pub(super) async fn _action_revoke_all_devices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = v!([v!(["user_id", "=", recs.id()?.to_value()])]);
        let sessions = recs.model("res.session").search(&domain, 0, None, None).await?;
        let not_current = sessions
            .filtered(|d| {
                Box::pin(async move { Ok(!d.get("is_current").await?.is_truthy()) })
            })
            .await?;
        not_current.call("_revoke", &[], &Object::new()).await?;
        Ok(Ret::Value(v!({"type": "ir.actions.client", "tag": "reload"})))
    }
}

// ---------------------------------------------------------------------------
// Login helpers (res_users.py:856-878, 863-866)
// ---------------------------------------------------------------------------

method! {
    /// `_get_invalidation_fields()` (res_users.py:856): the field names whose
    /// change invalidates the per-user caches. Python returns a set; the port
    /// returns a list in a stable order.
    pub(super) async fn _get_invalidation_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut fields: Vec<String> = vec![
            "group_ids".to_string(),
            "active".to_string(),
            "lang".to_string(),
            "tz".to_string(),
            "company_id".to_string(),
            "company_ids".to_string(),
        ];
        // *self._get_session_token_fields()
        let session_fields = call_value(recs, "_get_session_token_fields", &[], &Object::new()).await?;
        for name in session_fields.as_slice().unwrap_or_default() {
            let name = name.to_string();
            if !fields.contains(&name) {
                fields.push(name);
            }
        }
        Ok(Ret::Value(Value::from_vec(fields)))
    }
}

method! {
    /// `_update_last_login()` (res_users.py:863): only create new records to
    /// avoid any side-effect on concurrent transactions.
    pub(super) async fn _update_last_login(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.model("res.users.log").sudo(true).call("create", &[v!([v!({})])], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_login_domain(login)` (res_users.py:869).
    pub(super) async fn _get_login_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let login: String = p.get("login", String::new())?;
        p.done()?;
        let domain = odoo_orm::domains::Domain::condition("login", "=", Value::from(login));
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_get_email_domain(email)` (res_users.py:873).
    pub(super) async fn _get_email_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email: String = p.get("email", String::new())?;
        p.done()?;
        let domain = odoo_orm::domains::Domain::condition(
            "email",
            "=ilike",
            Value::from(odoo_tools::sql::escape_like_value(&email)),
        );
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_get_login_order()` (res_users.py:877).
    pub(super) async fn _get_login_order(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from(recs.class().order())))
    }
}

// ---------------------------------------------------------------------------
// The request context and company caches (res_users.py:816-853, 749-756)
// ---------------------------------------------------------------------------

method! {
    /// `context_get()` (res_users.py:816): the user context, ensuring the lang
    /// and uid are set. Use read() to not read other fields: this must work
    /// while modifying the schema of models res.users or res.partner.
    pub(super) async fn context_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // use read() to not read other fields
        let read = recs.env().user().read(Some(&["lang", "tz"]), "false").await?;
        let mut context = match read.into_iter().next() {
            Some(context) => context,
            // except IndexError: user not found, no context information
            None => return Ok(Ret::Value(Value::object())),
        };
        context.shift_remove("id");

        // ensure lang is set and available
        // context > request > company > english > any lang installed
        let installed = call_value(&recs.model("res.lang"), "get_installed", &[], &Object::new()).await?;
        let langs: Vec<String> = installed
            .as_slice()
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.idx(0).and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut lang = context.get("lang").and_then(Value::as_str).map(str::to_string);
        let is_installed = |lang: &Option<String>| {
            lang.as_deref().map(|code| langs.iter().any(|l| l == code)).unwrap_or(false)
        };
        if !is_installed(&lang) {
            lang = request_best_lang();
            if !is_installed(&lang) {
                lang = recs
                    .env()
                    .user()
                    .with_context(vals! {"prefetch_fields": false})
                    .recs("company_id")
                    .await?
                    .recs("partner_id")
                    .await?
                    .get("lang")
                    .await?
                    .as_str()
                    .map(str::to_string);
                if !is_installed(&lang) {
                    let mut fallback = DEFAULT_LANG.to_string();
                    if !langs.iter().any(|l| l == DEFAULT_LANG) {
                        fallback = langs.first().cloned().unwrap_or_else(|| DEFAULT_LANG.to_string());
                    }
                    lang = Some(fallback);
                }
            }
        }
        context.insert("lang".to_string(), Value::from(lang.unwrap_or_else(|| DEFAULT_LANG.to_string())));

        // ensure uid is set
        context.insert("uid".to_string(), Value::from(recs.env().uid()));

        Ok(Ret::Value(Value::Object(context)))
    }
}

method! {
    /// `_get_company_ids()` (res_users.py:846): use search() instead of
    /// `self.company_ids` to avoid extra query for `active_test`.
    pub(super) async fn _get_company_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = v!([v!(["active", "=", true]), v!(["user_ids", "in", recs.id()?.to_value()])]);
        let companies = recs.model("res.company").search(&domain, 0, None, None).await?;
        // (self.company_id | self.env['res.company'].search(domain))._ids
        let mut ids: Vec<Value> = Vec::new();
        let mut seen: std::collections::HashSet<i64> = std::collections::HashSet::new();
        let company_id = recs.get("company_id").await?;
        if let Some(id) = company_id.to_i64() {
            seen.insert(id);
            ids.push(Value::from(id));
        }
        for company in companies.iter() {
            if let Id::Db(id) = company.id()? {
                if seen.insert(id) {
                    ids.push(Value::from(id));
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(ids)))
    }
}

method! {
    /// `action_get()` (res_users.py:852).
    pub(super) async fn action_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let action = recs
            .sudo(true)
            .env()
            .ref_("base.action_res_users_my", true)
            .await?
            .ok_or_else(|| OdooError::internal("base.action_res_users_my not found"))?;
        let read = action.read(None, "_classic_read").await?;
        let action = read
            .into_iter()
            .next()
            .ok_or_else(|| OdooError::internal("base.action_res_users_my.read() returned nothing"))?;
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `_reset_cached_properties()` (res_users.py:749): reset the lazy
    /// properties `company` & `companies` on all envs of the current user.
    ///
    /// The port's `Environment` recomputes `company()` / `companies()` on
    /// every call and carries no cached-property map (`odoo.tools.func.
    /// reset_cached_properties` is a documented drop of odoo-tools), so the
    /// loop keeps only the env selection of the Python source.
    pub(super) async fn _reset_cached_properties(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for env in recs.env().transaction().envs() {
            let user = env.user();
            if recs.contains(&user)? {
                // Python: reset_cached_properties(env) -- nothing to reset in
                // the port (see the method docstring)
            }
        }
        Ok(Ret::None)
    }
}
