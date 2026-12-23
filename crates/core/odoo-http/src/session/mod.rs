//! Port of `odoo/http/session.py` (unit: http-session).
//!
//! The Python `Session` is a `dict` subclass with bookkeeping slots
//! (`can_save`, `is_dirty`, `is_new`, `should_rotate`, `sid`, `version`)
//! next to its data; the port keeps the contract newtype
//! [`Session`] over the data (docs/HTTP_DESIGN.md §3 — http-core's
//! `Request` stores it as-is) and carries the slots in reserved keys of
//! the same map, hidden behind accessors and skipped by
//! [`Session::data`] / [`SessionStore::save`]. Everything else of the
//! Python file is ported here; the [`SessionStore`] lives in the
//! [`store`](self::store) submodule (the Python `shelve` store replaced by
//! one JSON file per session id under `config.session_dir`).

pub mod store;

use std::net::Ipv6Addr;
use std::sync::OnceLock;

use base64::Engine as _;
use ipnet::Ipv6Net;
use once_cell::sync::Lazy;
use rand::RngCore;
use regex::Regex;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_tools::misc::hash::{adler32, consteq_str};

use crate::geoip::GeoIP;
use crate::requestlib::Request;
use crate::response::CookieExpiration;
use crate::root;
use store::SessionStore;

/// The default lang to use when the browser doesn't specify it.
pub const DEFAULT_LANG: &str = "en_US";

/// The default duration of a user session cookie (`SESSION_LIFETIME`).
/// Inactive sessions are reaped server-side as well with a threshold that
/// can be set via an optional config parameter `sessions.max_inactivity_seconds`.
pub const SESSION_LIFETIME: i64 = 60 * 60 * 24 * 7; // 1 week

/// URL paths for which automatic session rotation is disabled
/// (`SESSION_ROTATION_EXCLUDED_PATHS`) — naughty list, don't add more
/// routes in it.
pub const SESSION_ROTATION_EXCLUDED_PATHS: [&str; 3] = [
    "/websocket/on_closed",
    "/websocket/peek_notifications",
    "/websocket/update_bus_presence",
];

/// The default duration before a session is rotated, changing the session
/// id (also on the cookie) but keeping the same content
/// (`SESSION_ROTATION_INTERVAL`).
pub const SESSION_ROTATION_INTERVAL: i64 = 60 * 60 * 3; // 3 hours

/// The header to pass in a request to skip the soft session rotation
/// (`SESSION_ROTATION_INTERVAL_HEADER_SKIP`).
pub const SESSION_ROTATION_INTERVAL_HEADER_SKIP: &str = "X-Odoo-Skip-Session-Rotation-Interval";

/// After a session is rotated, the session should be kept for a couple of
/// seconds to account for network delay between multiple requests which are
/// made at the same time and all use the same old cookie
/// (`SESSION_DELETION_TIMER`).
pub const SESSION_DELETION_TIMER: i64 = 120;

/// The amount of bytes of the session that will remain static and can be
/// used for calculating the csrf token and be stored inside the database
/// (`STORED_SESSION_BYTES`).
///
/// Note: `requestlib.rs` (unit http-core) mirrors this constant because it
/// needs it before this unit landed; the integrator replaces the mirror
/// with an import of this one.
pub const STORED_SESSION_BYTES: usize = 42;

/// The frequency with which a device's activity is updated
/// (`DEVICE_ACTIVITY_UPDATE_FREQUENCY`).
pub const DEVICE_ACTIVITY_UPDATE_FREQUENCY: i64 = 3600; // 1 hour

// TODO: remove `84` length when v18.4 is deprecated
// This will invalidate sessions generated with the old sid generator
/// `_base64_urlsafe_re`.
static BASE64_URLSAFE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[A-Za-z0-9_-]{84,86}$").unwrap());

/// `_session_identifier_re`.
static SESSION_IDENTIFIER_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[A-Za-z0-9_-]{42}$").unwrap());

// ---------------------------------------------------------------------------
// Exceptions
// ---------------------------------------------------------------------------

/// The message of the `SessionExpiredException("session is too old")` of
/// `check`.
pub const SESSION_TOO_OLD: &str = "session is too old";

/// The message of the `SessionExpiredException` of `check` when the session
/// token no longer matches.
pub const SESSION_TOKEN_MISMATCH: &str =
    "session token mismatch; likely because the user credentials changed";

/// `SessionExpiredException`: the session is expired or its token no longer
/// matches (`check`).
///
/// The port has one error type (`OdooError`, docs/ARCHITECTURE.md), so the
/// exception is raised through this constructor, mapping it onto the
/// variant with the same HTTP status (Python's `http_status = FORBIDDEN`
/// -> `AccessError`, 403). The exception *type* is lost in the mapping;
/// the dispatchers recognize it with [`is_session_expired`] (see the
/// status file).
pub fn session_expired(message: impl Into<String>) -> OdooError {
    OdooError::access(message)
}

/// Whether the error is the `SessionExpiredException` of this module
/// (`isinstance(exc, SessionExpiredException)` of the dispatchers).
pub fn is_session_expired(error: &OdooError) -> bool {
    matches!(error, OdooError::AccessError(message)
        if message == SESSION_TOO_OLD || message == SESSION_TOKEN_MISMATCH)
}

/// The message `CheckIdentityException` is raised with by the addons that
/// ask the user to re-authenticate.
pub const CHECK_IDENTITY: &str = "You need to re-authenticate to perform this action";

/// `CheckIdentityException`: a `SessionExpiredException` raised when a user
/// is requested to re-authenticate.
///
/// Python's subclass only changes the log level (DEBUG); the port maps it
/// onto the same `OdooError` variant as [`session_expired`]. The
/// dispatchers cannot tell it apart from a plain session expiry yet (same
/// caveat as above, see the status file).
pub fn check_identity(message: impl Into<String>) -> OdooError {
    OdooError::access(message)
}

// ---------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------

/// The bookkeeping keys of the Python `Session` object. They live in the
/// session map under reserved names (a leading NUL, impossible in JSON
/// keys) so they can never collide with session data; the accessors below
/// and [`Session::data`] / [`Session::len`] / [`Session::keys`] /
/// [`Session::iter`] hide them, and [`SessionStore::save`] does not write
/// them to disk (Python keeps the bookkeeping in `__slots__`, outside the
/// dict).
const SID_KEY: &str = "\0sid";
const CAN_SAVE_KEY: &str = "\0can_save";
const IS_DIRTY_KEY: &str = "\0is_dirty";
const IS_NEW_KEY: &str = "\0is_new";
const SHOULD_ROTATE_KEY: &str = "\0should_rotate";
const VERSION_KEY: &str = "\0version";

/// Whether a session key is one of the bookkeeping keys.
fn is_reserved_key(key: &str) -> bool {
    key.starts_with('\0')
}

/// A session: the Python `Session` is a `dict` subclass with typed accessors
/// (`uid`, `db`, `login`, `context`, `debug`, `session_token`); the port is a
/// newtype over the ordered map `Object`, with the same accessors.
///
/// The bookkeeping slots of the Python object (`sid`, `can_save`, `is_dirty`,
/// `is_new`, `should_rotate`, `version`) are read and written with the
/// [`Session::sid`]-style methods below. Reading through `Deref<Target =
/// Object>` sees them (`get`, `contains_key`); iteration and length do not
/// ([`Session::iter`], [`Session::keys`], [`Session::len`]), like Python's
/// `__iter__` / `__len__` which only see the data dict.
#[derive(Clone, Debug, Default)]
pub struct Session(pub Object);

/// `json.loads(json.dumps(value))`: normalize a value through a JSON round
/// trip (`Session.__setitem__`), e.g. tuples become arrays.
fn json_round_trip(value: Value) -> Value {
    Value::from_json(value.to_json())
}

/// `time.time()`: seconds since the epoch, like Python's float clock.
fn time_time() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// `secrets.token_urlsafe(nbytes)`: `os.urandom` bytes, base64url-encoded
/// without padding.
pub fn token_urlsafe(nbytes: usize) -> String {
    let mut bytes = vec![0u8; nbytes];
    rand::rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// What a model call returned (`Ret` -> `Value`), for the dynamic calls of
/// this module.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} returned a recordset, expected a value"))),
    }
}

/// What a model call returned when Python expects a dict.
fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    ret_value(ret, what)?
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict")))
}

impl Session {
    /// `Session(data, sid, new=False)`.
    pub fn new(data: Object, sid: impl Into<String>, new: bool) -> Session {
        let mut session = Session(Object::new());
        session.set_can_save(true);
        session.update(&data);
        session.set_is_dirty(false);
        session.set_is_new(new);
        session.set_should_rotate(false);
        session.set_sid(sid);
        session.set_version(None);
        session
    }

    //
    // The bookkeeping slots.
    //

    /// `self.sid`.
    pub fn sid(&self) -> &str {
        self.0.get(SID_KEY).and_then(Value::as_str).unwrap_or("")
    }

    /// `self.sid = ...`.
    pub fn set_sid(&mut self, sid: impl Into<String>) {
        self.0.insert(SID_KEY.into(), Value::from(sid.into()));
    }

    /// `self.can_save`: whether the session may be written back to the
    /// store (`save_session`); defaults to `True`, as in `__init__`.
    pub fn can_save(&self) -> bool {
        self.0.get(CAN_SAVE_KEY).and_then(Value::as_bool).unwrap_or(true)
    }

    /// `self.can_save = ...`.
    pub fn set_can_save(&mut self, can_save: bool) {
        self.0.insert(CAN_SAVE_KEY.into(), Value::from(can_save));
    }

    /// `self.is_dirty`: whether the session data changed since it was
    /// loaded; defaults to `False`.
    pub fn is_dirty(&self) -> bool {
        self.0.get(IS_DIRTY_KEY).and_then(Value::as_bool).unwrap_or(false)
    }

    /// `self.is_dirty = ...`.
    pub fn set_is_dirty(&mut self, is_dirty: bool) {
        self.0.insert(IS_DIRTY_KEY.into(), Value::from(is_dirty));
    }

    /// `self.is_new`: whether the session was created in this request.
    pub fn is_new(&self) -> bool {
        self.0.get(IS_NEW_KEY).and_then(Value::as_bool).unwrap_or(false)
    }

    /// `self.is_new = ...`.
    pub fn set_is_new(&mut self, is_new: bool) {
        self.0.insert(IS_NEW_KEY.into(), Value::from(is_new));
    }

    /// `self.should_rotate`.
    pub fn should_rotate(&self) -> bool {
        self.0.get(SHOULD_ROTATE_KEY).and_then(Value::as_bool).unwrap_or(false)
    }

    /// `self.should_rotate = ...`.
    pub fn set_should_rotate(&mut self, should_rotate: bool) {
        self.0.insert(SHOULD_ROTATE_KEY.into(), Value::from(should_rotate));
    }

    /// `self.version`: the `(mtime_ns, inode)` of the loaded session file,
    /// used by [`SessionStore::refresh`] to detect changes on disk.
    pub fn version(&self) -> Option<(i64, i64)> {
        let version = self.0.get(VERSION_KEY)?;
        let items = version.as_array()?;
        if items.len() != 2 {
            return None;
        }
        Some((items[0].to_i64()?, items[1].to_i64()?))
    }

    /// `self.version = ...`.
    pub fn set_version(&mut self, version: Option<(i64, i64)>) {
        match version {
            Some((mtime_ns, inode)) => {
                self.0.insert(VERSION_KEY.into(), v!([mtime_ns, inode]));
            }
            None => {
                self.0.shift_remove(VERSION_KEY);
            }
        }
    }

    //
    // The dict interface (`__getitem__`/`__setitem__`/`__delitem__`/
    // `__len__`/`__iter__`/`clear`): reading is `Deref<Target = Object>`,
    // writing goes through these methods so the dirty flag is maintained.
    //

    /// `session[key] = value`: normalize the value through a JSON round
    /// trip (`json.loads(json.dumps(value))`) and flag the session dirty
    /// when the value is new or changed.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<Value>) {
        let key = key.into();
        let value = json_round_trip(value.into());
        if !self.0.get(&key).is_some_and(|old| old.py_eq(&value)) {
            self.set_is_dirty(true);
        }
        self.0.insert(key, value);
    }

    /// `del session[key]` (raises like the Python `KeyError`).
    pub fn remove(&mut self, key: &str) -> OdooResult<Value> {
        match self.0.shift_remove(key) {
            Some(value) => {
                self.set_is_dirty(true);
                Ok(value)
            }
            None => Err(OdooError::internal(format!("KeyError: {key:?}"))),
        }
    }

    /// `session.pop(key)`.
    pub fn pop(&mut self, key: &str) -> OdooResult<Value> {
        self.remove(key)
    }

    /// `session.setdefault(key, value)`.
    pub fn setdefault(&mut self, key: &str, value: impl Into<Value>) -> Value {
        if let Some(existing) = self.0.get(key) {
            return existing.clone();
        }
        let value = value.into();
        self.set(key, value.clone());
        value
    }

    /// `session.update(data)`: `__setitem__` for every pair, like the
    /// Python `MutableMapping.update`.
    pub fn update(&mut self, data: &Object) {
        for (key, value) in data {
            self.set(key.clone(), value.clone());
        }
    }

    /// `session.clear()`: clear the data keys (the bookkeeping slots
    /// survive, like the Python `__slots__` outside `__data`).
    pub fn clear(&mut self) {
        self.0.retain(|key, _| is_reserved_key(key));
        self.set_is_dirty(true);
    }

    /// `len(session)`: the number of data keys (the bookkeeping keys are
    /// not part of the Python dict).
    pub fn len(&self) -> usize {
        self.0.iter().filter(|(key, _)| !is_reserved_key(key)).count()
    }

    /// Whether the session holds no data key.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether `key in session` (`__contains__`, data keys only).
    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key) && !is_reserved_key(key)
    }

    /// `iter(session)`: the data keys, in order.
    pub fn keys(&self) -> impl Iterator<Item = &str> + '_ {
        self.0.keys().map(String::as_str).filter(|key| !is_reserved_key(key))
    }

    /// `iter(session.items())`: the data key/value pairs, in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> + '_ {
        self.0
            .iter()
            .map(|(key, value)| (key.as_str(), value))
            .filter(|(key, _)| !is_reserved_key(key))
    }

    /// `dict(session)`: a copy of the data keys only — what
    /// [`SessionStore::save`] writes to disk.
    pub fn data(&self) -> Object {
        self.iter().map(|(key, value)| (key.to_string(), value.clone())).collect()
    }

    //
    // Session properties.
    //

    /// `session.uid`.
    pub fn uid(&self) -> Value {
        self.get("uid").cloned().unwrap_or(null)
    }

    /// `session.uid = ...`.
    pub fn set_uid(&mut self, uid: impl Into<Value>) {
        self.set("uid", uid);
    }

    /// `session.uid` as an id, when it holds one.
    pub fn uid_opt(&self) -> Option<i64> {
        self.uid().to_i64()
    }

    /// `session.db`.
    pub fn db(&self) -> Value {
        self.get("db").cloned().unwrap_or(null)
    }

    /// `session.db = ...`.
    pub fn set_db(&mut self, db: impl Into<Value>) {
        self.set("db", db);
    }

    /// `session.login`.
    pub fn login(&self) -> Value {
        self.get("login").cloned().unwrap_or(null)
    }

    /// `session.login = ...`.
    pub fn set_login(&mut self, login: impl Into<Value>) {
        self.set("login", login);
    }

    /// `session.context`.
    pub fn context(&self) -> Option<&Object> {
        self.get("context").and_then(Value::as_object)
    }

    /// `session.context['key'] = ...`: mutate the context dict in place,
    /// like the Python does (this does *not* flag the session dirty, the
    /// in-place mutation of a nested dict bypasses `__setitem__`).
    pub fn context_mut(&mut self) -> OdooResult<&mut Object> {
        self.0
            .get_mut("context")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| OdooError::internal("session has no context dict"))
    }

    /// `session.debug`.
    pub fn debug(&self) -> Value {
        self.get("debug").cloned().unwrap_or(null)
    }

    /// `session.debug = ...`.
    pub fn set_debug(&mut self, debug: impl Into<Value>) {
        self.set("debug", debug);
    }

    /// `session.session_token`.
    pub fn session_token(&self) -> Value {
        self.get("session_token").cloned().unwrap_or(null)
    }

    /// `session.session_token = ...`.
    pub fn set_session_token(&mut self, session_token: impl Into<Value>) {
        self.set("session_token", session_token);
    }
}

impl std::ops::Deref for Session {
    type Target = Object;

    /// Raw reads on the underlying map. The inherent methods
    /// ([`Session::len`], [`Session::keys`], [`Session::iter`],
    /// [`Session::contains`], [`Session::data`]) shadow the `Object` ones
    /// and skip the bookkeeping keys.
    fn deref(&self) -> &Object {
        &self.0
    }
}

// ---------------------------------------------------------------------------
// Device
// ---------------------------------------------------------------------------

/// A device the session was used from (`Device`, a `TypedDict`): the port
/// is a struct converting to and from the `Value::Object` stored under
/// `session['_devices']`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    /// `ip_address`: the collapsed IP address (see [`collapse_ip_address`]).
    pub ip_address: String,
    /// `user_agent`.
    pub user_agent: String,
    /// `first_activity`: epoch seconds.
    pub first_activity: i64,
    /// `last_activity`: epoch seconds, `None` until the device is used
    /// again (`update_device`).
    pub last_activity: Option<i64>,
    /// `country`.
    pub country: Option<String>,
    /// `city`.
    pub city: Option<String>,
    /// `trusted` (`NotRequired`): `None` when the key is absent.
    pub trusted: Option<bool>,
}

impl Device {
    /// The `Value::Object` stored in `session['_devices']` (`trusted` is
    /// omitted when absent, like the `NotRequired` key).
    pub fn to_object(&self) -> Object {
        let mut object = Object::new();
        object.insert("ip_address".into(), Value::from(self.ip_address.clone()));
        object.insert("user_agent".into(), Value::from(self.user_agent.clone()));
        object.insert("first_activity".into(), Value::from(self.first_activity));
        object.insert(
            "last_activity".into(),
            self.last_activity.map(Value::from).unwrap_or(null),
        );
        object.insert("country".into(), self.country.clone().map(Value::from).unwrap_or(null));
        object.insert("city".into(), self.city.clone().map(Value::from).unwrap_or(null));
        if let Some(trusted) = self.trusted {
            object.insert("trusted".into(), Value::from(trusted));
        }
        object
    }

    /// Read a device out of `session['_devices']`.
    pub fn from_value(value: &Value) -> OdooResult<Device> {
        let object = value
            .as_object()
            .ok_or_else(|| OdooError::internal("a session device must be a dict"))?;
        Ok(Device {
            ip_address: object.get("ip_address").and_then(Value::as_str).unwrap_or_default().to_string(),
            user_agent: object.get("user_agent").and_then(Value::as_str).unwrap_or_default().to_string(),
            first_activity: object.get("first_activity").and_then(Value::to_i64).unwrap_or_default(),
            last_activity: object.get("last_activity").and_then(Value::to_i64),
            country: object.get("country").and_then(Value::as_str).map(str::to_string),
            city: object.get("city").and_then(Value::as_str).map(str::to_string),
            trusted: object.get("trusted").and_then(Value::as_bool),
        })
    }
}

// ---------------------------------------------------------------------------
// Module functions
// ---------------------------------------------------------------------------

/// The dictionary to initialise a new session with (`get_default_session`).
pub fn get_default_session() -> Object {
    vals! {
        "context": v!({}),
        "create_time": Value::from(time_time()),
        "db": null,
        "debug": "",
        "login": null,
        "uid": null,
        "session_token": null,
        "_devices": v!({}),
        "_device_salt": token_urlsafe(32),
    }
}

/// `get_session_max_inactivity(env)`: the server-side inactivity threshold
/// of a session, from the `sessions.max_inactivity_seconds` config
/// parameter, or [`SESSION_LIFETIME`].
pub async fn get_session_max_inactivity(env: Option<&Environment>) -> OdooResult<i64> {
    let Some(env) = env else {
        return Ok(SESSION_LIFETIME);
    };
    if env.cr().is_closed() {
        return Ok(SESSION_LIFETIME);
    }
    let icp = env.model("ir.config_parameter").sudo(true);
    let value = ret_value(
        icp.call("get_int", &[v!("sessions.max_inactivity_seconds")], &Object::new()).await?,
        "ir.config_parameter.get_int",
    )?;
    // `ICP.get_int(...) or SESSION_LIFETIME`: 0 and None fall back.
    Ok(value.to_i64().filter(|&value| value != 0).unwrap_or(SESSION_LIFETIME))
}

/// Authenticate the current user with the given db, login and
/// credential (`authenticate`). If successful, store the authentication
/// parameters in the current session, unless multi-factor-auth (MFA) is
/// activated. In that case, that last part will be done by
/// [`finalize`].
///
/// .. versionchanged:: saas-15.3
///     The current request is no longer updated using the user and
///     context of the session when the authentication is done using
///     a database different than request.db. It is up to the caller
///     to open a new cursor/registry/env on the given database.
///
/// Returns the `auth_info` dict of `res.users.authenticate`.
pub async fn authenticate(
    session: &mut Session,
    env: &Environment,
    credential: &Object,
) -> OdooResult<Object> {
    let request =
        root::request_opt().ok_or_else(|| OdooError::internal("authenticate requires a request"))?;
    // `request.httprequest.url_root.rstrip('/')`: the port's raw request has
    // no WSGI url_scheme, the scheme is assumed to be http (see the status
    // file).
    let host = request.httprequest().host().unwrap_or_default();
    let wsgienv = vals! {
        "interactive": true,
        "base_location": format!("http://{host}"),
        "HTTP_HOST": host,
        "REMOTE_ADDR": request.remote_addr().unwrap_or_default(),
    };
    let env = env.derived(None, None, Some(false))?;
    let auth_info = env
        .model("res.users")
        .call(
            "authenticate",
            &[Value::Object(credential.clone()), Value::Object(wsgienv)],
            &Object::new(),
        )
        .await?;
    let auth_info = ret_object(auth_info, "res.users.authenticate")?;
    let pre_uid = auth_info
        .get("uid")
        .and_then(Value::to_i64)
        .ok_or_else(|| OdooError::internal("res.users.authenticate did not return a uid"))?;

    session.set_uid(null);
    session.set("pre_login", credential.get("login").cloned().unwrap_or(null));
    session.set("pre_uid", Value::from(pre_uid));

    // if 2FA is disabled we finalize immediately. Python short-circuits the
    // `or`: `_mfa_url()` is not called when MFA is skipped.
    let mfa_skipped = auth_info.get("mfa").and_then(Value::as_str) == Some("skip");
    let mut mfa_url = null;
    if !mfa_skipped {
        mfa_url = ret_value(
            env.model("res.users").browse(pre_uid).call("_mfa_url", &[], &Object::new()).await?,
            "res.users._mfa_url",
        )?;
    }
    if mfa_skipped || !mfa_url.is_truthy() {
        finalize(session, &env).await?;
    }

    // Python: `request.session is session` — the port compares the session
    // ids (the request stores a clone; see the status file).
    if request.session().sid() == session.sid()
        && request.db().as_deref() == Some(env.registry().db_name.as_str())
    {
        let new_env = env.derived(session.uid_opt(), session.context().cloned(), None)?;
        request.set_env(new_env);
        // `get_lang(request.env(user=pre_uid)).code`: the odoo-tools
        // `get_lang` stands in for the env as a `Value` until `res.lang`
        // lands (its body is a `todo!` of the tools port).
        let lang = odoo_tools::misc::get_lang(&null, None).code;
        let host_id = env.context().get("host_id").cloned().unwrap_or(null);
        let website_id = env.context().get("website_id").cloned().unwrap_or(null);
        request.update_context(vals! {"lang": lang, "host_id": host_id, "website_id": website_id})?;
    }

    Ok(auth_info)
}

/// Finalizes a partial session, should be called on MFA validation
/// to convert a partial / pre-session into a logged-in one (`finalize`).
pub async fn finalize(session: &mut Session, env: &Environment) -> OdooResult<()> {
    let login = session.pop("pre_login")?;
    let uid = session.pop("pre_uid")?;
    let uid = uid.to_i64().ok_or_else(|| OdooError::internal("session pre_uid is not an integer"))?;

    let env = env.derived(Some(uid), None, None)?;
    let user_context = ret_value(
        env.model("res.users").call("context_get", &[], &Object::new()).await?,
        "res.users.context_get",
    )?;
    let user_context = user_context.as_object().cloned().unwrap_or_default();

    session.set_should_rotate(true);
    session.update(&vals! {
        "db": Value::from(env.registry().db_name.clone()),
        "login": login,
        "uid": Value::from(uid),
        "context": Value::Object(user_context),
        "session_token": ret_value(
            env.user().call("_compute_session_token", &[Value::from(session.sid())], &Object::new()).await?,
            "res.users._compute_session_token",
        )?,
    });
    env.user().call("_after_session_login", &[], &Object::new()).await?;
    Ok(())
}

/// `logout(session, keep_db=False)`: log the session out, keeping the
/// database name when asked.
pub async fn logout(session: &mut Session, keep_db: bool) -> OdooResult<()> {
    // `db = session.db if keep_db else get_default_session()['db']` (None)
    let db = if keep_db { session.db() } else { null };
    let debug = session.debug();
    session.clear();
    let mut defaults = get_default_session();
    defaults.insert("db".into(), db);
    defaults.insert("debug".into(), debug);
    session.update(&defaults);
    let lang = match root::request_opt() {
        Some(request) => request.default_lang(),
        None => DEFAULT_LANG.to_string(),
    };
    session.context_mut()?.insert("lang".into(), Value::from(lang));
    session.set_should_rotate(true);

    // `if request and request.env:` — the port's `request.env()` errors
    // where the Python attribute would be `None` (http-core deviation).
    if let Some(request) = root::request_opt() {
        if let Ok(env) = request.env() {
            env.model("ir.http").call("_post_logout", &[], &Object::new()).await?;
        }
    }
    Ok(())
}

/// `touch(session)`: flag the session for saving.
pub fn touch(session: &mut Session) {
    session.set_is_dirty(true);
}

/// `collapse_ip_address(ip_address)`: keep the /64 network prefix of an
/// IPv6 address, leave everything else (IPv4, garbage) as it is.
///
/// IPv6 unicast and anycast addresses are commonly structured with a 64-bit
/// network prefix and a 64-bit interface identifier. The interface identifier
/// is designed to identify a network interface and may change over time (for
/// example, due to privacy extensions). Using the /64 prefix for device
/// identification avoids treating the same network endpoint as multiple
/// devices when only the interface identifier changes.
/// The downside is that it is no longer possible to tell apart different
/// hosts in a same network (e.g. multiple coworkers in a same building).
pub fn collapse_ip_address(ip_address: &str) -> String {
    // `str(ipaddress.IPv6Network(f'{ip_address}/64', strict=False))` —
    // `strict=False` masks the host bits (`truncate`), the
    // `AddressValueError` of a non-IPv6 address being suppressed.
    match ip_address.parse::<Ipv6Addr>() {
        Ok(ip) => Ipv6Net::new(ip, 64)
            .map(|net| net.trunc().to_string())
            .unwrap_or_else(|_| ip_address.to_string()),
        Err(_) => ip_address.to_string(),
    }
}

/// The key of a device in `session['_devices']`: no collision with different
/// IP addresses (`f'{ip_address_key.encode().hex()}{adler32(user_agent):x}'`).
fn device_key(ip_address_key: &str, user_agent: &str) -> String {
    format!("{}{:x}", hex::encode(ip_address_key), adler32(user_agent.as_bytes()))
}

/// The `session['_devices']` map, mutably.
fn devices_mut(session: &mut Session) -> OdooResult<&mut Object> {
    session
        .0
        .get_mut("_devices")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| OdooError::internal("session has no _devices dict"))
}

/// Write a device back into `session['_devices']`. Python mutates the
/// nested dict in place; the port's [`get_device`] hands back a copy.
fn store_device(session: &mut Session, device: &Device) -> OdooResult<()> {
    let key = device_key(&device.ip_address, &device.user_agent);
    devices_mut(session)?.insert(key, Value::Object(device.to_object()));
    Ok(())
}

/// The device of the current request (`get_device`).
///
/// :return: dict that corresponds to the current device
pub fn get_device(session: &mut Session, request: &Request) -> OdooResult<Device> {
    // TODO (v20): remove backward compatibility
    if !session.contains("_devices") {
        session.set("_devices", v!({}));
    }

    let ip_address = request.remote_addr().unwrap_or_default();
    let ip_address_key = collapse_ip_address(&ip_address);
    // `request.httprequest.user_agent.string`: the raw User-Agent header.
    let user_agent = request.httprequest().header("user-agent").unwrap_or_default();
    // No collision with different IP addresses
    let key = device_key(&ip_address_key, &user_agent);

    if let Some(existing) = session.get("_devices").and_then(|devices| devices.get(&key)) {
        return Device::from_value(existing);
    }

    let geoip = GeoIP::new(&ip_address);
    let new_device = Device {
        ip_address: ip_address_key,
        user_agent,
        first_activity: chrono::Local::now().timestamp(),
        last_activity: None,
        country: geoip.country_record().country_name.clone(),
        city: geoip.city_record().city_name.clone(),
        // First device in a session is always trusted (`not session['_devices']`,
        // evaluated before the insertion).
        trusted: Some(session.get("_devices").is_none_or(Value::is_empty)),
    };
    devices_mut(session)?.insert(key, Value::Object(new_device.to_object()));
    session.set_is_dirty(true);
    Ok(new_device)
}

/// Update the activity of the device of the current request
/// (`update_device`).
///
/// :return: dict if the current device has been updated, ``None`` otherwise
pub fn update_device(session: &mut Session, request: &Request) -> OdooResult<Option<Device>> {
    if session.get("_trace_disable").is_some_and(Value::is_truthy) {
        // To avoid generating useless logs, e.g. for automated technical sessions,
        // a session can be flagged with `_trace_disable`. This should never be done
        // without a proper assessment of the consequences for auditability.
        // Non-admin users have no direct or indirect way to set this flag, so it can't
        // be abused by unprivileged users. Such sessions will of course still be
        // subject to all other auditing mechanisms (server logs, web proxy logs,
        // metadata tracking on modified records, etc.)
        return Ok(None);
    }

    let mut device = get_device(session, request)?;

    let now = chrono::Local::now().timestamp();
    // `if device['last_activity'] and (now - device['last_activity']) < ...`
    if device.last_activity.is_some_and(|last_activity| last_activity != 0)
        && now - device.last_activity.unwrap() < DEVICE_ACTIVITY_UPDATE_FREQUENCY
    {
        return Ok(None);
    }

    device.last_activity = Some(now);
    store_device(session, &device)?;
    session.set_is_dirty(true);
    Ok(Some(device))
}

/// Record the fingerprint of the device of the current request
/// (`update_device_fingerprint`).
///
/// :return: ``True`` if the current device is trusted, ``False`` otherwise
pub fn update_device_fingerprint(
    session: &mut Session,
    request: &Request,
    fingerprint: &str,
) -> OdooResult<bool> {
    let mut device = get_device(session, request)?;
    if device.trusted == Some(true) {
        session.set("_device_fingerprint", fingerprint);
    } else {
        // `session.setdefault('_device_fingerprint', fingerprint)`: when the
        // key is missing it is stored (and the session flagged dirty) and
        // the new fingerprint compares equal to itself.
        let stored = match session.get("_device_fingerprint").and_then(Value::as_str) {
            Some(existing) => existing.to_string(),
            None => {
                session.set("_device_fingerprint", fingerprint);
                fingerprint.to_string()
            }
        };
        if consteq_str(&stored, fingerprint) {
            device.trusted = Some(true);
            store_device(session, &device)?;
            session.set_is_dirty(true);
        } else {
            log::warn!(
                target: "odoo.http",
                "Untrusted device for session {} (uid={}): {} {}",
                session.sid().chars().take(8).collect::<String>(),
                session.uid(),
                device.ip_address,
                device.user_agent,
            );
            device.trusted = Some(false);
            store_device(session, &device)?;
            session.set_is_dirty(true);
        }
    }
    Ok(device.trusted == Some(true))
}

/// Compute the session token of the current user (determined using
/// ``session['uid']``) and save it in the session (`update_session_token`).
///
/// :param env: An environment to access ``res.users``.
pub async fn update_session_token(session: &mut Session, env: &Environment) -> OdooResult<()> {
    // `env['res.users'].browse(session['uid'])` — a `None` uid browses the
    // empty recordset, like the Python.
    let user = match session.uid_opt() {
        Some(uid) => env.model("res.users").browse(uid),
        None => env.model("res.users").browse(()),
    };
    let session_token = ret_value(
        user.call("_compute_session_token", &[Value::from(session.sid())], &Object::new()).await?,
        "res.users._compute_session_token",
    )?;
    session.set("session_token", session_token);
    Ok(())
}

/// The `request_or_env: Request | Environment` parameter of `check`.
#[derive(Clone, Copy)]
pub enum RequestOrEnv<'a> {
    /// A request: the environment is its own (`request_or_env.env`).
    Request(&'a Request),
    /// The environment itself (`request_or_env` is an `Environment`).
    Environment(&'a Environment),
}

/// Verify that the session is not expired, and that the token saved
/// in the session matches the session token computed for the user
/// (`check`).
///
/// The session token changes when some sensitive informations about
/// the user changed: active, login, password, ...
///
/// On success, it logs the request in the ``res.device.log`` and
/// returns.
///
/// On failure, it logs the session out (but keep the database) and
/// raises a `SessionExpiredException` with an appropriate
/// message. See also [`logout`].
///
/// :raises SessionExpiredException: when the session is expired.
pub async fn check(session: &mut Session, request_or_env: RequestOrEnv<'_>) -> OdooResult<()> {
    let (request, env) = match request_or_env {
        RequestOrEnv::Environment(env) => (None, env.clone()),
        RequestOrEnv::Request(request) => (Some(request.clone()), request.env()?),
    };
    session_store().delete_old_sessions(session)?;
    // Make sure we don't use a deleted session that can be saved again
    if session.get("deletion_time").and_then(Value::to_f64).unwrap_or(f64::INFINITY) <= time_time() {
        logout(session, true).await?;
        return Err(session_expired(SESSION_TOO_OLD));
    }
    // `env['res.users'].browse(session['uid'])` — a `None` uid browses the
    // empty recordset, like the Python.
    let user = match session.uid_opt() {
        Some(uid) => env.model("res.users").browse(uid),
        None => env.model("res.users").browse(()),
    };
    let expected = ret_value(
        user.call("_compute_session_token", &[Value::from(session.sid())], &Object::new()).await?,
        "res.users._compute_session_token",
    )?;
    if expected.is_truthy() {
        // TODO: use secrets.compare_digest
        let session_token = session.get("session_token").and_then(Value::as_str).unwrap_or_default();
        if consteq_str(expected.as_str().unwrap_or_default(), session_token) {
            if request.is_some() {
                env.model("res.device.log").call("_update_device", &[], &Object::new()).await?;
            }
            return Ok(());
        }
        // If the session token is not valid, we check if the legacy
        // version works and convert the session token to the new one
        let legacy_expected = ret_value(
            user.call("_legacy_session_token_hash_compute", &[Value::from(session.sid())], &Object::new())
                .await?,
            "res.users._legacy_session_token_hash_compute",
        )?;
        if legacy_expected.is_truthy()
            && consteq_str(legacy_expected.as_str().unwrap_or_default(), session_token)
        {
            session.set("session_token", expected);
            if request.is_some() {
                env.model("res.device.log").call("_update_device", &[], &Object::new()).await?;
            }
            return Ok(());
        }
    }
    logout(session, true).await?;
    Err(session_expired(SESSION_TOKEN_MISMATCH))
}

/// `session_store()`: the process-wide [`SessionStore`], stored in
/// `config.session_dir` (`@functools.cache session_store()`).
pub fn session_store() -> &'static SessionStore {
    _session_store()
}

/// `_session_store()`: the store constructor, kept public like the Python
/// function that can be patched.
pub fn _session_store() -> &'static SessionStore {
    static SESSION_STORE: OnceLock<SessionStore> = OnceLock::new();
    SESSION_STORE.get_or_init(|| {
        let session_dir = odoo::config::config().session_dir();
        log::debug!(target: "odoo.http", "HTTP sessions stored in: {}", session_dir.display());
        SessionStore::new(Some(&session_dir))
    })
}

/// Save a modified session on disk (`save_session`).
///
/// :param env: an environment to compute the session token.
///     MUST be left ``None`` (in which case it uses the request's
///     env) UNLESS the database changed.
pub async fn save_session(request: &Request, env: Option<&Environment>) -> OdooResult<()> {
    let mut sess = request.session();
    // Python: `if env is None: env = request.env` — the attribute is `None`
    // when the request has no environment; the port's `request.env()`
    // errors instead, which becomes `None` here.
    let env = match env {
        Some(env) => Some(env.clone()),
        None => request.env().ok(),
    };

    if !sess.can_save() {
        return Ok(());
    }

    if sess.should_rotate() {
        session_store().rotate(&mut sess, env.as_ref(), false).await?; // it saves
    } else if sess.uid().is_truthy()
        && time_time()
            >= sess.get("create_time").and_then(Value::to_f64).unwrap_or(f64::INFINITY)
                + SESSION_ROTATION_INTERVAL as f64
        && !SESSION_ROTATION_EXCLUDED_PATHS.contains(&request.path().as_str())
        && request.header(SESSION_ROTATION_INTERVAL_HEADER_SKIP).is_none()
    {
        session_store().rotate(&mut sess, env.as_ref(), true).await?;
    } else if sess.is_dirty() {
        session_store().save(&sess)?;
    }

    let cookies = request.cookies().await;
    let cookie_sid = cookies.get("session_id").and_then(Value::as_str);
    if sess.is_dirty() || cookie_sid != Some(sess.sid()) {
        let max_age = get_session_max_inactivity(env.as_ref()).await?;
        request
            .future_response()
            .set_cookie(
                "session_id",
                sess.sid(),
                Some(max_age),
                CookieExpiration::Default,
                Some("/"),
                None,
                false,
                true,
                None,
                "required",
            )
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::requestlib::HttpRequest;
    use bytes::Bytes;
    use std::path::PathBuf;

    fn dummy_request(path: &str, remote_addr: Option<&str>, user_agent: Option<&str>) -> Request {
        let mut builder = http::Request::builder().method(http::Method::GET).uri(path);
        if let Some(user_agent) = user_agent {
            builder = builder.header(http::header::USER_AGENT, user_agent);
        }
        let http = builder.body(Bytes::new()).unwrap();
        Request::new(HttpRequest::new(http, remote_addr.map(str::to_string)))
    }

    /// `collapse_ip_address`: the /64 prefix of an IPv6 address, the input
    /// for anything else.
    #[test]
    fn test_collapse_ip_address() {
        assert_eq!(collapse_ip_address("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::/64");
        assert_eq!(collapse_ip_address("2001:db8::abc"), "2001:db8::/64");
        assert_eq!(collapse_ip_address("::1"), "::/64");
        // IPv4 addresses are not collapsed
        assert_eq!(collapse_ip_address("192.168.1.1"), "192.168.1.1");
        assert_eq!(collapse_ip_address(""), "");
        assert_eq!(collapse_ip_address("not an ip"), "not an ip");
    }

    /// `get_default_session`: the keys and shapes of the fresh session dict.
    #[test]
    fn test_get_default_session() {
        let defaults = get_default_session();
        assert_eq!(defaults.len(), 9);
        assert!(defaults.get("context").is_some_and(Value::is_empty));
        assert!(defaults.get("create_time").is_some_and(Value::is_number));
        assert!(defaults.get("db").unwrap().is_null());
        assert_eq!(defaults.get("debug").and_then(Value::as_str), Some(""));
        assert!(defaults.get("login").unwrap().is_null());
        assert!(defaults.get("uid").unwrap().is_null());
        assert!(defaults.get("session_token").unwrap().is_null());
        assert!(defaults.get("_devices").is_some_and(Value::is_empty));
        // `secrets.token_urlsafe()` with its default 32 bytes -> 43 chars
        let salt = defaults.get("_device_salt").and_then(Value::as_str).unwrap();
        assert_eq!(salt.len(), 43);
        assert!(salt.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
    }

    /// `get_session_max_inactivity` without an environment.
    #[tokio::test]
    async fn test_get_session_max_inactivity() {
        assert_eq!(get_session_max_inactivity(None).await.unwrap(), SESSION_LIFETIME);
    }

    /// The session properties: getters default like the Python dict `get`s,
    /// setters go through `__setitem__` (JSON round trip, dirty flag).
    #[test]
    fn test_session_properties() {
        let mut session = Session::new(Object::new(), "sid".to_string(), false);
        assert!(session.uid().is_null());
        assert!(session.db().is_null());
        assert!(session.login().is_null());
        assert!(session.debug().is_null());
        assert!(session.session_token().is_null());
        assert!(!session.is_dirty());

        session.set_uid(42);
        assert!(session.is_dirty());
        session.set_is_dirty(false);
        session.set_db("mydb");
        session.set_login("admin");
        session.set_debug("assets");
        session.set_session_token("token");
        assert_eq!(session.uid().to_i64(), Some(42));
        assert_eq!(session.db().as_str(), Some("mydb"));
        assert_eq!(session.login().as_str(), Some("admin"));
        assert_eq!(session.debug().as_str(), Some("assets"));
        assert_eq!(session.session_token().as_str(), Some("token"));

        // `__setitem__` normalizes through a JSON round trip and only flags
        // dirty when the value changed
        session.set_is_dirty(false);
        session.set("x", v!([1, 2]));
        assert_eq!(session.get("x"), Some(&v!([1, 2])));
        assert!(session.is_dirty());
        session.set_is_dirty(false);
        session.set("x", v!([1, 2]));
        assert!(!session.is_dirty());
    }

    /// `len`, `keys`, `iter`, `contains` and `data` see the data keys only;
    /// the bookkeeping slots survive `clear`.
    #[test]
    fn test_session_data_vs_slots() {
        let mut session = Session::new(vals! {"uid": 1, "db": "d"}, "a-sid", true);
        assert!(session.is_new());
        assert_eq!(session.sid(), "a-sid");
        assert_eq!(session.len(), 2);
        session.set("extra", "v");
        assert_eq!(session.keys().collect::<Vec<_>>(), ["uid", "db", "extra"]);
        assert!(session.contains("uid"));
        assert!(!session.contains(SID_KEY));
        assert_eq!(session.data().len(), 3);

        session.clear();
        assert!(session.is_empty());
        assert!(session.is_dirty());
        assert_eq!(session.sid(), "a-sid");
        // the slots survive clear() untouched, like the Python `__slots__`
        assert!(session.is_new());
        assert!(session.can_save());
        assert!(!session.should_rotate());
        assert_eq!(session.version(), None);
    }

    /// `remove` / `pop` / `setdefault`.
    #[test]
    fn test_session_remove_pop_setdefault() {
        let mut session = Session::new(vals! {"a": 1}, "sid", false);
        assert_eq!(session.pop("a").unwrap(), v!(1));
        assert!(session.is_dirty());
        session.set_is_dirty(false);
        assert!(session.pop("a").is_err());

        assert_eq!(session.setdefault("k", "one").as_str(), Some("one"));
        assert_eq!(session.setdefault("k", "two").as_str(), Some("one"));
    }

    /// The exception constructors map onto `AccessError` (HTTP 403, the
    /// `http_status` of `SessionExpiredException`).
    #[test]
    fn test_session_expired_exception() {
        let error = session_expired(SESSION_TOO_OLD);
        assert_eq!(error.http_status(), 403);
        assert!(is_session_expired(&error));
        assert!(is_session_expired(&session_expired(SESSION_TOKEN_MISMATCH)));
        assert!(!is_session_expired(&OdooError::access("some other access error")));
        assert_eq!(check_identity(CHECK_IDENTITY).http_status(), 403);
    }

    /// `get_device`: the first device of a session is trusted, the same
    /// ip/ua pair is recognized afterwards, and `_trace_disable` disables
    /// the activity update.
    #[test]
    fn test_get_and_update_device() {
        let mut session = Session::new(Object::new(), "sid", false);
        let request = dummy_request("/x", Some("192.168.1.1"), Some("TestUA/1.0"));

        let device = get_device(&mut session, &request).unwrap();
        assert_eq!(device.ip_address, "192.168.1.1");
        assert_eq!(device.user_agent, "TestUA/1.0");
        assert_eq!(device.trusted, Some(true));
        assert!(session.is_dirty());
        // stored under the computed key, in the collapsed form
        let devices = session.get("_devices").unwrap();
        assert_eq!(devices.len(), Some(1));

        // the same ip/ua pair resolves to the stored device
        session.set_is_dirty(false);
        let again = get_device(&mut session, &request).unwrap();
        assert_eq!(again, device);
        assert!(!session.is_dirty());

        // `update_device` stamps `last_activity`, then rate-limits
        let updated = update_device(&mut session, &request).unwrap().unwrap();
        assert!(updated.last_activity.is_some());
        assert!(update_device(&mut session, &request).unwrap().is_none());

        // a second device of the same session is untrusted
        let other = dummy_request("/x", Some("10.0.0.9"), Some("OtherUA/2.0"));
        let device2 = get_device(&mut session, &other).unwrap();
        assert_eq!(device2.trusted, Some(false));
    }

    /// `update_device` honours `_trace_disable`.
    #[test]
    fn test_update_device_trace_disable() {
        let mut session = Session::new(Object::new(), "sid", false);
        session.set("_trace_disable", true);
        let request = dummy_request("/x", Some("192.168.1.1"), Some("UA"));
        assert!(update_device(&mut session, &request).unwrap().is_none());
        assert!(session.get("_devices").is_none_or(Value::is_empty));
    }

    /// `update_device_fingerprint`: the first fingerprint of an
    /// (untrusted) device is accepted and trusts it.
    #[test]
    fn test_update_device_fingerprint() {
        let mut session = Session::new(Object::new(), "sid", false);
        let request = dummy_request("/x", Some("192.168.1.1"), Some("UA"));
        assert!(update_device_fingerprint(&mut session, &request, "fpr").unwrap());
        assert_eq!(session.get("_device_fingerprint").and_then(Value::as_str), Some("fpr"));
        // already trusted: any fingerprint is recorded
        assert!(update_device_fingerprint(&mut session, &request, "fpr2").unwrap());
        assert_eq!(session.get("_device_fingerprint").and_then(Value::as_str), Some("fpr2"));
    }

    /// An untrusted device with a different fingerprint is rejected.
    #[test]
    fn test_update_device_fingerprint_untrusted() {
        let mut session = Session::new(Object::new(), "sid", false);
        let request = dummy_request("/x", Some("192.168.1.1"), Some("UA"));
        let device = get_device(&mut session, &request).unwrap();
        // make the existing device untrusted and plant a foreign fingerprint
        let key = device_key(&device.ip_address, &device.user_agent);
        let mut stored = device.to_object();
        stored.insert("trusted".into(), Value::from(false));
        devices_mut(&mut session).unwrap().insert(key, Value::Object(stored));
        session.set("_device_fingerprint", "stolen");

        assert!(!update_device_fingerprint(&mut session, &request, "attacker").unwrap());
        // the device was marked untrusted in the session
        let device = get_device(&mut session, &request).unwrap();
        assert_eq!(device.trusted, Some(false));
    }

    /// `touch` flags the session for saving.
    #[test]
    fn test_touch() {
        let mut session = Session::new(Object::new(), "sid", false);
        touch(&mut session);
        assert!(session.is_dirty());
    }

    /// `save_session`: a dirty session is written to the store and the
    /// session_id cookie is prepared on the future response; a session
    /// with `can_save = False` is left alone; a clean session whose cookie
    /// already matches gets no cookie.
    #[tokio::test]
    async fn test_save_session_dirty_and_can_save() {
        // the global store reads `config.session_dir`: point the data dir of
        // the process at a scratch directory (this test is the only user of
        // `session_store()` in the test binary)
        static SCRATCH_DIR: OnceLock<PathBuf> = OnceLock::new();
        let scratch = SCRATCH_DIR.get_or_init(|| {
            let dir =
                std::env::temp_dir().join(format!("odoo_http_save_session_{}", std::process::id()));
            odoo::config::update_config(|config| config.data_dir = Some(dir.display().to_string()));
            dir
        });
        let session_dir = odoo::config::config().session_dir();

        // dirty: saved on disk + Set-Cookie prepared
        let mut session = session_store().new_session();
        let sid = session.sid().to_string();
        session.set("visited", "/web/login");
        let request = dummy_request("/web/login", Some("127.0.0.1"), None);
        request.set_session(session);
        save_session(&request, None).await.unwrap();

        let path = session_dir.join(sid.chars().take(2).collect::<String>()).join(&sid);
        assert!(path.exists(), "the dirty session was not saved in {}", session_dir.display());
        let set_cookies: Vec<String> = request
            .future_response()
            .headers()
            .get_all(http::header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok().map(str::to_string))
            .collect();
        assert_eq!(set_cookies.len(), 1, "{set_cookies:?}");
        // the ported `dump_cookie` quotes values containing '_' (http-core
        // quirk, see the status file) — compare quote-free
        assert!(
            set_cookies[0].replace('"', "").starts_with(&format!("session_id={sid}")),
            "{}",
            set_cookies[0]
        );
        assert!(set_cookies[0].contains(&format!("Max-Age={SESSION_LIFETIME}")), "{}", set_cookies[0]);
        assert!(set_cookies[0].contains("HttpOnly"), "{}", set_cookies[0]);

        // can_save = False: nothing saved, no cookie
        let mut session = session_store().new_session();
        let sid = session.sid().to_string();
        session.set_can_save(false);
        session.set("visited", "/web/login");
        let request = dummy_request("/web/login", Some("127.0.0.1"), None);
        request.set_session(session);
        save_session(&request, None).await.unwrap();
        let path = session_dir.join(sid.chars().take(2).collect::<String>()).join(&sid);
        assert!(!path.exists());
        assert!(request.future_response().headers().get(http::header::SET_COOKIE).is_none());

        // clean session whose cookie already matches: no Set-Cookie
        let session = session_store().new_session();
        let sid = session.sid().to_string();
        session_store().save(&session).unwrap();
        let http = http::Request::builder()
            .method(http::Method::GET)
            .uri("/web/login")
            .header(http::header::COOKIE, format!("session_id={sid}"))
            .body(Bytes::new())
            .unwrap();
        let request = Request::new(HttpRequest::new(http, Some("127.0.0.1".to_string())));
        let loaded = session_store().get(&sid, false);
        request.set_session(loaded);
        save_session(&request, None).await.unwrap();
        assert!(request.future_response().headers().get(http::header::SET_COOKIE).is_none());

        let _ = std::fs::remove_dir_all(scratch);
    }
}
