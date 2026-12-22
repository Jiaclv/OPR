//! Port of `odoo/addons/base/models/ir_http.py` (unit base-ir-http).
//!
//! `ir.http` is the abstract model the HTTP layer dispatches through: the URL
//! slug helpers (`_slugify` / `_slug` / `_unslug`), the routing-map hooks, the
//! authentication hooks and the web client's translation helpers.
//!
//! The HTTP types (`odoo_http::Request`, `Response`, the session) are the
//! contracts of the odoo-http crate; this addon reads the current request
//! through `odoo_http::root::request()` like a ported controller does. The
//! pieces that still cannot cross the ORM calling convention (`Ret` cannot
//! carry a `Response`, a `RoutingMap` or converter objects) keep a `todo!`
//! naming the replacement — see the status file
//! `porting/status/base-ir-http.md`. The werkzeug machinery of the Python file
//! (the converters, `FasterRule`, `LazyCompiledBuilder`, `RequestUID`) lives in
//! odoo-http's routing map (unit http-routing) and is not ported here.
//!
//! Submodules, one per remaining Python file of the unit: `ir_profile.py`
//! ([`ir_profile`]), `ir_profile_query.py` ([`ir_profile_query`]) and
//! `res_device.py` ([`res_device`]).

#[path = "ir_http/ir_profile.rs"]
pub mod ir_profile;
#[path = "ir_http/ir_profile_query.rs"]
pub mod ir_profile_query;
#[path = "ir_http/res_device.rs"]
pub mod res_device;

pub use ir_profile::{BaseEnableProfilingWizard, IrProfile, ProfileParams};
pub use ir_profile_query::IrProfileQuery;
pub use res_device::{ResDevice, ResDeviceLog, ResSession};

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_http::dispatcher::SAFE_HTTP_METHODS;
use odoo_http::requestlib::{is_cors_preflight, MatchedRoute};
use odoo_http::root;
use odoo_http::session::{check_identity, is_session_expired, session_expired, RequestOrEnv};
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

/// `_logger = logging.getLogger(__name__)`.
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.ir_http")
}

/// The current request (`request` of odoo.http), with the unbound case made
/// explicit: the hooks are only meaningful inside a request.
fn request_of(hook: &str) -> OdooResult<odoo_http::requestlib::Request> {
    root::request_opt().ok_or_else(|| {
        OdooError::internal(format!("no request bound (set by the application door): {hook:?}"))
    })
}

/// `EXTENSION_TO_WEB_MIMETYPES`: see also the mimetypes module
/// (https://docs.python.org/3/library/mimetypes.html and odoo.tools.mimetypes).
pub const EXTENSION_TO_WEB_MIMETYPES: &[(&str, &str)] = &[
    (".css", "text/css"),
    (".less", "text/less"),
    (".scss", "text/scss"),
    (".js", "text/javascript"),
    (".xml", "text/xml"),
    (".csv", "text/csv"),
    (".html", "text/html"),
];

/// `AuthRequirements` (a `typing.TypedDict`, `total=False`): what
/// `_must_check_identity` reports about the current session. Absent keys are
/// the type defaults (`false` / `None`), like `dict.get` in the Python code.
#[derive(Debug, Clone, Default)]
pub struct AuthRequirements {
    /// `logout`: True if a full login is required.
    pub logout: bool,
    /// `check_identity`: True if an identity check is required.
    pub check_identity: bool,
    /// `mfa`: True if multi-factor authentication is required.
    pub mfa: bool,
    /// `first_fa_method`: previously used first-factor authentication method
    /// (used to avoid reusing the same method as a second factor).
    pub first_fa_method: Option<String>,
    /// `fingerprint_check`: True if re-authentication can be fully completed
    /// using the device fingerprint alone.
    pub fingerprint_check: bool,
    /// `log_reason`: message to be logged if `logout` or `check_identity` is
    /// True.
    pub log_reason: Option<String>,
}

impl AuthRequirements {
    /// The dict the Python code returns (`{}` when everything is absent).
    pub fn to_value(&self) -> Value {
        let mut result = Object::new();
        if self.logout {
            result.insert("logout".into(), Value::from(true));
        }
        if self.check_identity {
            result.insert("check_identity".into(), Value::from(true));
        }
        if self.mfa {
            result.insert("mfa".into(), Value::from(true));
        }
        if let Some(method) = &self.first_fa_method {
            result.insert("first_fa_method".into(), Value::from(method.as_str()));
        }
        if self.fingerprint_check {
            result.insert("fingerprint_check".into(), Value::from(true));
        }
        if let Some(reason) = &self.log_reason {
            result.insert("log_reason".into(), Value::from(reason.as_str()));
        }
        Value::Object(result)
    }
}

/// `CheckIdentityResult` (a `typing.TypedDict`, `total=False`): the reply of
/// `_check_identity` when no credential is provided, or when an additional
/// authentication factor is required (`None` means "identity checked").
#[derive(Debug, Clone, Default)]
pub struct CheckIdentityResult {
    /// `auth_methods`: list of available authentication methods.
    pub auth_methods: Option<Vec<String>>,
    /// `mfa`: True if a second authentication factor is required.
    pub mfa: Option<bool>,
}

impl CheckIdentityResult {
    /// The dict the Python code returns.
    pub fn to_value(&self) -> Value {
        let mut result = Object::new();
        if let Some(methods) = &self.auth_methods {
            result.insert("auth_methods".into(), Value::from_vec(methods.iter().map(String::as_str)));
        }
        if let Some(mfa) = self.mfa {
            result.insert("mfa".into(), Value::from(mfa));
        }
        Value::Object(result)
    }
}

/// `ir.http` (a `models.AbstractModel`): the modular HTTP routing hooks.
pub struct IrHttp;

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.http").abstract_().description("HTTP Routing")
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_is_valid_char", _is_valid_char).model(),
            Method::new("_slugify_one", _slugify_one).model(),
            Method::new("_slugify", _slugify).model(),
            Method::new("_slug", _slug).model(),
            Method::new("_unslug", _unslug).model(),
            Method::new("_get_converters", _get_converters).model(),
            Method::new("_match", _match).model(),
            Method::new("_get_host_id_from_domain", _get_host_id_from_domain)
                .model()
                .ormcache("default", &["domain_name"]),
            Method::new("_get_public_users", _get_public_users).model(),
            Method::new("_auth_method_bearer", _auth_method_bearer).model(),
            Method::new("_auth_method_user", _auth_method_user).model(),
            Method::new("_auth_method_none", _auth_method_none).model(),
            Method::new("_auth_method_public", _auth_method_public).model(),
            Method::new("_authenticate", _authenticate).model(),
            Method::new("_authenticate_explicit", _authenticate_explicit).model(),
            Method::new("_geoip_resolve", _geoip_resolve).model(),
            Method::new("_sanitize_cookies", _sanitize_cookies).model(),
            Method::new("_pre_dispatch", _pre_dispatch).model(),
            Method::new("_dispatch", _dispatch).model(),
            Method::new("_post_dispatch", _post_dispatch).model(),
            Method::new("_post_logout", _post_logout).model(),
            Method::new("_handle_error", _handle_error).model(),
            Method::new("_serve_fallback", _serve_fallback).model(),
            Method::new("_redirect", _redirect).model(),
            Method::new("_generate_routing_rules", _generate_routing_rules).model(),
            Method::new("routing_map", routing_map).model().ormcache("routing", &["key"]),
            Method::new("_gc_sessions", _gc_sessions).autovacuum(true),
            Method::new("_get_translations_for_webclient", _get_translations_for_webclient).model(),
            Method::new("_get_web_translations_modules", _get_web_translations_modules).model(),
            Method::new("_get_web_translations_lang", _get_web_translations_lang).model(),
            Method::new("_get_web_translations_hash", _get_web_translations_hash)
                .model()
                .ormcache("default", &["frozenset(modules)", "lang"]),
            Method::new("_get_cached_web_translations_hash", _get_cached_web_translations_hash).model(),
            Method::new("_is_allowed_cookie", _is_allowed_cookie).model(),
            Method::new("_verify_request_recaptcha_token", _verify_request_recaptcha_token).model(),
            Method::new("_must_check_identity", _must_check_identity).model(),
            Method::new("_check_identity", _check_identity).model(),
        ]
    }
}

// ---------------------------------------------------------------------------
// The pure helpers, associated functions of the classmethods (the registered
// methods above delegate to them, so dynamic calls keep working).
// ---------------------------------------------------------------------------

/// The marks of `unicodedata.category(ch).startswith("M")` (Mn, Mc, Me).
static MARK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{M}").unwrap());
/// Python's `re.match(r"\w", ch)`: a letter (`L*`), a number (`N*`) or the
/// underscore. (The Rust regex `\w` also carries marks and connector
/// punctuation, so the Python character classes are written out.)
static WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_]").unwrap());
/// The `-+` collapsing of `_slugify_one`.
static COLLAPSING_DASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-+").unwrap());
/// The Bearer token of an Authorization header
/// (`re.match(r"^bearer\s+(.+)$", header, re.IGNORECASE)`).
static BEARER_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^bearer\s+(.+)$").unwrap());

impl IrHttp {
    /// `@classmethod _is_valid_char(cls, ch)`: Returns True for any character
    /// allowed in a url.
    pub fn _is_valid_char(ch: char) -> bool {
        let mut buffer = [0u8; 4];
        let text = ch.encode_utf8(&mut buffer);
        MARK_RE.is_match(text) || (WORD_RE.is_match(text) && ch != '_')
    }

    /// `@classmethod _slugify_one(cls, value, max_length=None)`: transform a
    /// string to a slug that can be used in a url path.
    ///
    /// This method will first try to do the job with python-slugify if
    /// present. Otherwise, every character that is not a word character will
    /// be replaced by a dash '-', collapsing duplicates and removing boundary
    /// dashes.
    /// Example: ^h☺e$#!l(%l}o 你好& becomes h-e-l-l-o-你好
    ///
    /// The port always takes the manual NFKC path: python-slugify is an
    /// optional import of the Python file and is not ported (the behaviour is
    /// the one of an Odoo install without python-slugify).
    pub fn _slugify_one(value: &str, max_length: Option<usize>) -> String {
        let uni: String = value.chars().nfkc().collect();
        // Replace all non-word chars AND underscores with a single dash
        let slug: String = uni
            .chars()
            .map(|ch| if Self::_is_valid_char(ch) { ch } else { '-' })
            .collect();
        let slug = slug.trim_matches('-').to_lowercase();
        let slug = COLLAPSING_DASHES.replace_all(&slug, "-").into_owned();
        match max_length {
            // Python: `slug[:max_length]`
            Some(max_length) => slug.chars().take(max_length).collect(),
            None => slug,
        }
    }

    /// `@classmethod _slugify(cls, value, max_length=None, path=False)`.
    pub fn _slugify(value: &str, max_length: Option<usize>, path: bool) -> String {
        if !path {
            return Self::_slugify_one(value, max_length);
        }
        let mut res: Vec<String> = Vec::new();
        for part in value.split('/') {
            let s = Self::_slugify_one(part, max_length);
            if !s.is_empty() {
                res.push(s);
            }
        }
        // check if supported extension
        let (path_no_ext, ext) = split_ext(value);
        if EXTENSION_TO_WEB_MIMETYPES.iter().any(|(known, _)| *known == ext) {
            // Python: `res[-1] = cls._slugify_one(path_no_ext) + ext` — an
            // IndexError when the slugified parts are all empty, like Python.
            let index = res.len() - 1;
            res[index] = format!("{}{ext}", Self::_slugify_one(path_no_ext, None));
        }
        res.join("/")
    }

    /// `@classmethod _slug(cls, value)`: the URL part of a recordset (its id)
    /// or an `(id, name)` tuple (the id). Recordsets cannot travel through
    /// [`Value`]: the recordset form is carried as the id itself, the tuple
    /// form as a [`Value::Tuple`].
    pub fn _slug(value: &Value) -> String {
        if let Value::Tuple(items) = value {
            // Python: `str(value[0])`
            return items[0].to_string();
        }
        // Python: `str(value.id)`
        value.to_string()
    }

    /// `@classmethod _unslug(cls, value)`: `(None, int(value))`, or
    /// `(None, None)` when ``value`` is not an integer.
    ///
    /// (The port parses the common integer forms: an optional sign and
    /// digits; Python's `int()` also accepts `_` digit separators and
    /// non-ASCII digits, which URLs do not carry.)
    pub fn _unslug(value: &str) -> Value {
        let parsed = value.trim().parse::<i64>().ok();
        Value::Tuple(vec![null, parsed.map(Value::from).unwrap_or(null)])
    }
}

/// `os.path.splitext(value)` (posix and nt separators): the base and the
/// extension (with its leading dot) of the last path component; a leading dot
/// belongs to the base.
fn split_ext(value: &str) -> (&str, &str) {
    let basename_start = value.rfind(['/', '\\']).map(|index| index + 1).unwrap_or(0);
    let basename = &value[basename_start..];
    match basename.rfind('.') {
        Some(dot) if dot > 0 => {
            let at = basename_start + dot;
            (&value[..at], &value[at..])
        }
        _ => (value, ""),
    }
}

// ---------------------------------------------------------------------------
// The registered methods, in the order of the Python file.
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `@classmethod _is_valid_char(cls, ch)`: Returns True for any character
    /// allowed in a url.
    async fn _is_valid_char(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let ch: String = p.get("ch", String::new())?;
        p.done()?;
        let _ = recs;
        let mut chars = ch.chars();
        let (Some(single), None) = (chars.next(), chars.next()) else {
            return Err(OdooError::internal("_is_valid_char() expects one character"));
        };
        Ok(Ret::Value(IrHttp::_is_valid_char(single).into()))
    }
}

odoo_orm::method! {
    /// `@classmethod _slugify_one(cls, value, max_length=None)`: transform a
    /// string to a slug that can be used in a url path.
    async fn _slugify_one(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: String = p.get("value", String::new())?;
        let max_length: Option<i64> = p.opt("max_length")?;
        p.done()?;
        let _ = recs;
        let max_length = max_length.map(|length| length.max(0) as usize);
        Ok(Ret::Value(IrHttp::_slugify_one(&value, max_length).into()))
    }
}

odoo_orm::method! {
    /// `@classmethod _slugify(cls, value, max_length=None, path=False)`.
    async fn _slugify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: String = p.get("value", String::new())?;
        let max_length: Option<i64> = p.opt("max_length")?;
        let path: bool = p.get("path", false)?;
        p.done()?;
        let _ = recs;
        let max_length = max_length.map(|length| length.max(0) as usize);
        Ok(Ret::Value(IrHttp::_slugify(&value, max_length, path).into()))
    }
}

odoo_orm::method! {
    /// `@classmethod _slug(cls, value)`: the URL part of a recordset or an
    /// `(id, name)` tuple.
    async fn _slug(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = p.get("value", null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(IrHttp::_slug(&value).into()))
    }
}

odoo_orm::method! {
    /// `@classmethod _unslug(cls, value)`: `(None, int(value))`, or
    /// `(None, None)` when ``value`` is not an integer.
    async fn _unslug(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: String = p.get("value", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(IrHttp::_unslug(&value)))
    }
}

// ------------------------------------------------------
// Routing map
// ------------------------------------------------------

odoo_orm::method! {
    /// `@classmethod _get_converters(cls)`: the URL converters added to the
    /// werkzeug defaults: `{'model': ModelConverter, 'models':
    /// ModelsConverter, 'int': SignedIntConverter}`.
    ///
    /// The converters are `odoo_http::routing_map::converters::
    /// base_converters()`; the converter objects cannot travel through `Ret`
    /// (and the routing map reads them directly, ir_http.py:527).
    async fn _get_converters(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        todo!("TODO(port): ir_http.py:249 the converters are odoo_http::routing_map::converters::base_converters() (unit http-routing)")
    }
}

odoo_orm::method! {
    /// `@classmethod _match(cls, path_info)`: bind the routing map to the
    /// request environ and match the path
    /// (`routing_map().bind_to_environ(request.httprequest.environ).match(...,
    /// return_rule=True)`).
    ///
    /// In the port the match is `Application::get_db_router` +
    /// `RoutingMap::match_route` (unit http-routing, standing in for this
    /// method).
    async fn _match(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let path_info: String = p.get("path_info", String::new())?;
        p.done()?;
        let _ = (recs, path_info);
        todo!("TODO(port): ir_http.py:254 needs the per-db routing map — Application::get_db_router (unit http-routing)")
    }
}

/// `urllib3.util.parse_url(value)` reduced to what `_filter_domain` compares:
/// the `(host, netloc)` of the authority, `None` for an unparsable value (the
/// `LocationParseError`). The caller always passes `//host[:port]` or
/// `scheme://...` (ir_http.py:290).
fn parse_host_netloc(value: &str) -> Option<(String, String)> {
    let authority = if let Some((_scheme, after)) = value.split_once("://") {
        after
    } else if let Some(after) = value.strip_prefix("//") {
        after
    } else {
        // no authority at all: urllib3 parses the whole value as a path
        return None;
    };
    let authority = authority.split(['/', '?', '#']).next().unwrap_or("");
    // `Url.netloc` is `host[:port]` without the userinfo, `Url.host` the bare
    // host (lowercase, like urllib3 normalizes it)
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if authority.is_empty() {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
            (host, Some(port))
        }
        _ => (authority, None),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_lowercase();
    if host.is_empty() {
        return None;
    }
    let netloc = match port {
        Some(port) => format!("{host}:{port}"),
        None => host.clone(),
    };
    Some((host, netloc))
}

/// The `_filter_domain` closure of `_get_host_id_from_domain`: ignore the
/// ``scheme`` from the ``domain``, just match the ``netloc`` which is
/// host:port in the version of ``parse_url`` we use.
async fn filter_domain(website_domain: &Value, domain_name: &str, ignore_port: bool) -> bool {
    // Python: `parse_url(domain if '://' in str(domain) else f'//{domain}')`
    let left = if website_domain.to_string().contains("://") {
        website_domain.to_string()
    } else {
        format!("//{}", website_domain.to_string())
    };
    let right = if domain_name.contains("://") {
        domain_name.to_string()
    } else {
        format!("//{domain_name}")
    };
    let (Some((left_host, left_netloc)), Some((right_host, right_netloc))) =
        (parse_host_netloc(&left), parse_host_netloc(&right))
    else {
        // If a domain name is invalid, don't match with anything
        return false;
    };
    if ignore_port {
        left_host == right_host
    } else {
        left_netloc == right_netloc
    }
}

odoo_orm::method! {
    /// `@api.model @api.ormcache('domain_name') _get_host_id_from_domain(self, domain_name)`:
    /// Get the website that matches domain_name.
    ///
    /// First find the website for which the configured ``domain`` (after
    /// ignoring a potential scheme) is equal to the given ``domain_name``. If
    /// a match is found, return it immediately.
    ///
    /// If there is no website found for the given ``domain_name``, either
    /// fallback to the first found website (no matter its ``domain``).
    ///
    /// :param str domain_name: An URL (e.g. ``http://example.com:80/``)
    ///     from which the domain is extracted, or a domain name (e.g.
    ///     ``example.com``, possibly with a port) directly.
    ///
    /// :returns: The ID of the first website that matched the domain,
    ///     falling back on the website with lowest ``(sequence, id)``.
    async fn _get_host_id_from_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_name: String = p.get("domain_name", String::new())?;
        p.done()?;

        // Website = self.env['website'].sudo()
        // existings = Website.get_all().sorted(lambda w: (w.sequence, w.id))
        let website = recs.model("website").sudo(true);
        let existings = match website.call("get_all", &[], &Object::new()).await? {
            Ret::Records(records) => records,
            _ => return Err(OdooError::internal("website.get_all() did not return a recordset")),
        };
        let mut ordered: Vec<(i64, i64)> = Vec::with_capacity(existings.len());
        for record in existings.iter() {
            let sequence = record.get("sequence").await?.to_i64().unwrap_or(0);
            let id = record.ids()[0].as_i64().unwrap_or(0);
            ordered.push((sequence, id));
        }
        ordered.sort();
        let existings = existings
            .env()
            .model(existings.model_name())
            .browse(ordered.into_iter().map(|(_, id)| Id::Db(id)).collect::<Vec<_>>());

        // Filter for the exact domain (to filter out potential subdomains) due
        // to the use of ilike.
        // ``domain_name` could be an empty string, in that case multiple website
        // without a domain will be returned
        let exact = existings
            .clone()
            .filtered(|w| {
                let domain_name = domain_name.clone();
                Box::pin(async move {
                    let domain = w.get("domain").await?;
                    Ok(filter_domain(&domain, &domain_name, false).await)
                })
            })
            .await?;
        // If there is no domain matching for the given port, ignore the port.
        let ignoring_port = existings
            .clone()
            .filtered(|w| {
                let domain_name = domain_name.clone();
                Box::pin(async move {
                    let domain = w.get("domain").await?;
                    Ok(filter_domain(&domain, &domain_name, true).await)
                })
            })
            .await?;
        let matched = if !exact.is_empty() {
            exact
        } else if !ignoring_port.is_empty() {
            ignoring_port
        } else {
            // default to any
            existings
        };
        // Python: `... [:1].id` — None for an empty recordset.
        let id = matched.ids().first().map(Id::to_value).unwrap_or(null);
        Ok(Ret::Value(id))
    }
}

odoo_orm::method! {
    /// `@classmethod _get_public_users(cls)`: the ids of the public users.
    async fn _get_public_users(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env = request_of("_get_public_users")?.env()?;
        let users = get_public_users(&env).await?;
        Ok(Ret::Value(Value::from_vec(users)))
    }
}

/// The body of `_get_public_users`, on an explicit environment (the Python
/// classmethod reads `request.env`; the auth hooks pass the request's env).
///
/// Python: `[request.env['ir.model.data']._xmlid_to_res_model_res_id(
/// 'base.public_user')[1]]`.
async fn get_public_users(env: &Environment) -> OdooResult<Vec<i64>> {
    let ret = env
        .model("ir.model.data")
        .call("_xmlid_to_res_model_res_id", &[v!("base.public_user")], &Object::new())
        .await?;
    let Ret::Value(pair) = ret else {
        return Err(OdooError::internal("_xmlid_to_res_model_res_id() did not return a value"));
    };
    let res_id = pair
        .idx(1)
        .and_then(Value::to_i64)
        .ok_or_else(|| OdooError::internal("_xmlid_to_res_model_res_id() did not return a pair"))?;
    Ok(vec![res_id])
}

odoo_orm::method! {
    /// `@classmethod _auth_method_bearer(cls, routing)`: authenticate the
    /// request with a Bearer API key (`res.users.apikeys
    /// ._check_credentials`), or with the Sec- headers of an interactive
    /// browser request.
    async fn _auth_method_bearer(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let routing: Value = p.get("routing", Value::Object(Object::new()))?;
        p.done()?;
        let request = request_of("_auth_method_bearer")?;
        let routing = routing
            .as_object()
            .ok_or_else(|| OdooError::internal("_auth_method_bearer() expects the routing dict"))?
            .clone();
        // `routing['bearer_scope']`: 'rpc' scope does not really exist, we
        // basically require a global key (scope NULL)
        let bearer_scope = routing.get("bearer_scope").cloned().unwrap_or(null);

        let token = request
            .header("authorization")
            .and_then(|header| BEARER_TOKEN_RE.captures(&header).map(|caps| caps[1].to_string()));

        if let Some(token) = token {
            let env = request.env()?;
            // uid = request.env['res.users.apikeys']._check_credentials(
            //     scope=routing['bearer_scope'], key=token)
            let ret = env
                .model("res.users.apikeys")
                .call("_check_credentials", &[], &vals! {"scope": bearer_scope, "key": token.clone()})
                .await?;
            let Ret::Value(uid_value) = ret else {
                return Err(OdooError::internal("res.users.apikeys._check_credentials() did not return a value"));
            };
            let uid = uid_value.to_i64().unwrap_or(0);
            if uid == 0 {
                // Python: `raise Unauthorized(e, www_authenticate=WWWAuthenticate('bearer'))`
                // (401 + WWW-Authenticate) — the port has no 401 variant (the
                // generic HTTP-error gap, docs decision).
                return Err(OdooError::access("Invalid apikey"));
            }
            let env_uid = request.uid().unwrap_or(0);
            if env_uid != 0 && env_uid != uid {
                return Err(OdooError::AccessDenied(
                    "Session user does not match the used apikey.".to_string(),
                ));
            }
            request.update_env(Some(uid), None, None)?;
            let mut session = request.session();
            session.set_can_save(false); // stateless
            request.set_session(session);
            // Python: `threading.current_thread().req_ident = ('bearer',
            // token[:8])` — the thread identity is carried by the task-local
            // request; `server_log::set_req_ident` belongs to the server
            // wiring (unit http-server / integrator).
        } else {
            let has_sec_headers = request.header("sec-fetch-dest").as_deref() == Some("document")
                && request.header("sec-fetch-mode").as_deref() == Some("navigate")
                && matches!(
                    request.header("sec-fetch-site").as_deref(),
                    Some("none") | Some("same-origin")
                )
                && request.header("sec-fetch-user").as_deref() == Some("?1");
            if request.uid().unwrap_or(0) == 0 {
                // Python: `raise Unauthorized(..., www_authenticate=...)` (401).
                return Err(OdooError::access(
                    "User not authenticated, use an API Key with a Bearer Authorization header.",
                ));
            }
            if !has_sec_headers {
                // Python: `raise werkzeug.exceptions.Unauthorized(...)` (401).
                return Err(OdooError::access(
                    "Missing \"Authorization\" or Sec-headers for interactive usage.",
                ));
            }
        }
        // cls._authenticate_explicit(dict(routing, auth='user'))
        let mut user_routing = routing;
        user_routing.insert("auth".into(), v!("user"));
        self::_authenticate_explicit(recs, &[Value::Object(user_routing)], &Object::new(), cx).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _auth_method_user(cls, routing)`: the request must carry
    /// a connected (non-public) user.
    async fn _auth_method_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _routing: Value = p.get("routing", Value::Object(Object::new()))?;
        p.done()?;
        let request = request_of("_auth_method_user")?;
        let env = request.env()?;
        // Python: `if request.env.uid in [None] + cls._get_public_users():
        //     raise SessionExpiredException("user is not connected")` — the
        // port's environments carry uid 0 where Python has None.
        let uid = request.uid().unwrap_or(0);
        if uid == 0 || get_public_users(&env).await?.contains(&uid) {
            return Err(session_expired("user is not connected"));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _auth_method_none(cls, routing)`: reset the request env
    /// to a no-user environment.
    async fn _auth_method_none(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _routing: Value = p.get("routing", Value::Object(Object::new()))?;
        p.done()?;
        let request = request_of("_auth_method_none")?;
        let env = request.env()?;
        // Python: `request.env = api.Environment(request.env.cr, None,
        // request.env.context)` — the port's environment uid is not nullable:
        // the no-user environment is uid 0 (the serve_db convention).
        let no_user = Environment::new(
            env.cr().clone(),
            0,
            env.context().clone(),
            false,
            Arc::clone(env.registry()),
        )?;
        request.set_env(no_user.clone());
        // Python: `request.env.transaction.default_env = request.env` — the
        // transaction's default env has no public setter in odoo-orm.
        let _ = no_user;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _auth_method_public(cls, routing)`: log the request in as
    /// the public user.
    async fn _auth_method_public(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _routing: Value = p.get("routing", Value::Object(Object::new()))?;
        p.done()?;
        let request = request_of("_auth_method_public")?;
        // Python: `if request.env.uid is None: request.update_env(user=public_user.id)`
        if request.uid().unwrap_or(0) == 0 {
            let env = request.env()?;
            let public_user = env
                .ref_("base.public_user", true)
                .await?
                .ok_or_else(|| OdooError::missing("base.public_user not found"))?;
            let public_id = public_user.ids()[0].as_i64().unwrap_or(0);
            request.update_env(Some(public_id), None, None)?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _authenticate(cls, endpoint)`: run the auth method of the
    /// endpoint's routing; a CORS preflight forces `auth='none'`.
    ///
    /// The port receives the routing dict of the endpoint (the convention of
    /// router.rs::serve_ir_http, unit http-routing); the matched [`Route`] is
    /// read from the request, where `serve_db` stored it.
    async fn _authenticate(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let routing: Value = p.get("endpoint", Value::Object(Object::new()))?;
        p.done()?;
        let request = request_of("_authenticate")?;
        let routing = routing
            .as_object()
            .ok_or_else(|| OdooError::internal("_authenticate() expects the routing dict of the endpoint"))?
            .clone();
        let MatchedRoute { route, .. } = request
            .endpoint()
            .ok_or_else(|| OdooError::internal("no matched endpoint on this request (set by serve_db)"))?;
        let routing = if is_cors_preflight(&request, &route) {
            let mut forced = routing;
            forced.insert("auth".into(), v!("none"));
            Value::Object(forced)
        } else {
            Value::Object(routing)
        };
        self::_authenticate_explicit(recs, &[routing], &Object::new(), cx).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _authenticate_explicit(cls, routing)`: run the routing's
    /// auth method, then the re-authentication requirements of `user` routes.
    async fn _authenticate_explicit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let routing: Value = p.get("routing", Value::Object(Object::new()))?;
        p.done()?;
        let request = request_of("_authenticate_explicit")?;
        let routing = routing
            .as_object()
            .ok_or_else(|| OdooError::internal("_authenticate_explicit() expects the routing dict"))?
            .clone();
        let auth = routing.get("auth").and_then(Value::as_str).unwrap_or("none").to_string();
        let env = request.env()?;
        let mut session = request.session();

        let mut session_expired_exc: Option<OdooError> = None;
        // `if request.session.uid is not None:`
        if session.uid_opt().is_some() {
            // website_id listed here, not overridable on purpose.
            let mut safe_context = odoo_tools::misc::submap(
                env.context(),
                &["lang".to_string(), "tz".to_string(), "website_id".to_string()],
            );
            let mut checked = session.clone();
            // check(request.session, request)
            match odoo_http::session::check(&mut checked, RequestOrEnv::Request(&request)).await {
                Ok(()) => session = checked,
                Err(exc) if is_session_expired(&exc) => {
                    // save the traceback (the port keeps the error itself)
                    session_expired_exc = Some(exc);
                    // safe_context.update(request.session.context)
                    if let Some(context) = checked.context() {
                        for (key, value) in context {
                            safe_context.insert(key.clone(), value.clone());
                        }
                    }
                    session = checked;
                    // Python: `request.env = api.Environment(request.env.cr,
                    // None, safe_context)` — the port's uid is not nullable:
                    // the no-user environment is uid 0 (the serve_db
                    // convention).
                    let rebuilt = Environment::new(
                        env.cr().clone(),
                        0,
                        safe_context,
                        false,
                        Arc::clone(env.registry()),
                    )?;
                    request.set_env(rebuilt);
                }
                // other errors propagate untouched, like the Python `raise`
                Err(exc) => return Err(exc),
            }
        }
        // getattr(cls, f'_auth_method_{routing['auth']}')(routing)
        match recs
            .call(&format!("_auth_method_{auth}"), &[Value::Object(routing.clone())], &Object::new())
            .await
        {
            Ok(_) => {}
            // Python: `raise exc from session_expired_exc` — the second
            // expiry propagates with the first one as cause; the port has one
            // error type, so the first expiry wins.
            Err(exc) if is_session_expired(&exc) && session_expired_exc.is_some() => {
                return Err(session_expired_exc.expect("checked above"));
            }
            // Python: `raise`
            Err(exc) if is_session_expired(&exc) => return Err(exc),
            // Python: `except (AccessDenied, werkzeug.exceptions.HTTPException): raise`
            // — the werkzeug HTTPExceptions are raised by `facade::abort`,
            // which the port maps onto the user-error variants; the port
            // cannot tell them apart from the other errors (the generic
            // HTTP-error gap), so only AccessDenied is passed through here.
            Err(exc @ OdooError::AccessDenied(_)) => return Err(exc),
            // Python: `except Exception: _logger.warning(...); raise AccessDenied()`
            Err(exc) => {
                _logger().warning(format!(
                    "Exception during request Authentication. {exc}"
                ));
                return Err(OdooError::access_denied());
            }
        }

        // if routing['auth'] == 'user' and request.session.uid is not None
        //     and (must_check_identity := cls._must_check_identity()):
        if auth == "user" && session.uid_opt().is_some() {
            let requirements = self::_must_check_identity(recs, &[], &Object::new(), _cx).await?;
            let Ret::Value(requirements) = requirements else {
                return Err(OdooError::internal("_must_check_identity() did not return a value"));
            };
            let log_reason = requirements.get("log_reason").and_then(Value::as_str).map(str::to_string);
            if requirements.get("logout").is_some_and(Value::is_truthy) {
                if let Some(reason) = &log_reason {
                    let login = session.login().to_string();
                    let uid = session.uid_opt().unwrap_or(0);
                    _logger().info(format!("User {login:?} (uid: {uid}): {reason}"));
                }
                let uid = session.uid_opt().unwrap_or(0);
                return Err(session_expired(format!("User {uid} needs to login again")));
            }
            let check_identity_required = requirements.get("check_identity").is_some_and(Value::is_truthy)
                // routing.get('check_identity', True)
                && routing.get("check_identity").map_or(true, |value| value.is_truthy());
            if check_identity_required {
                if let Some(reason) = &log_reason {
                    let login = session.login().to_string();
                    let uid = session.uid_opt().unwrap_or(0);
                    _logger().info(format!("User {login:?} (uid: {uid}): {reason}"));
                }
                let uid = session.uid_opt().unwrap_or(0);
                return Err(check_identity(format!("User {uid} needs to confirm his identity")));
            }
        }
        // the session may have been mutated (check, auth methods): hand it back
        request.set_session(session);
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _geoip_resolve(cls)`: resolve the geoip record of the
    /// request.
    async fn _geoip_resolve(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        // Python: `request._geoip_resolve()` — the request-side method of
        // requestlib.py is not ported on `Request` yet (unit http-core; the
        // GeoIP reader itself is `odoo_http::geoip`).
        todo!("TODO(port): ir_http.py:425 uses request._geoip_resolve() (unit http-core)")
    }
}

odoo_orm::method! {
    /// `@classmethod _sanitize_cookies(cls, cookies)`: a hook, empty in base.
    async fn _sanitize_cookies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _cookies: Value = p.get("cookies", null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _pre_dispatch(cls, rule, args)`: the pre-dispatch hooks
    /// of every request: the upload limit, the dispatcher's own pre_dispatch,
    /// the language fallback and the read-access check of the path arguments.
    ///
    /// The port receives the routing dict of the rule and the path args (the
    /// convention of router.rs::serve_ir_http, unit http-routing); the typed
    /// [`MatchedRoute`] is read from the request, where `serve_db` stored it.
    async fn _pre_dispatch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _rule_routing: Value = p.get("rule", Value::Object(Object::new()))?;
        let _path_args: Value = p.get("args", Value::Object(Object::new()))?;
        p.done()?;
        let request = request_of("_pre_dispatch")?;
        let MatchedRoute { route, args: route_args } = request
            .endpoint()
            .ok_or_else(|| OdooError::internal("no matched endpoint on this request (set by serve_db)"))?;
        let env = request.env()?;

        let icp = env.model("ir.config_parameter").sudo(true);
        // Change the default database-wide 128MiB upload limit on the
        // ICP value. Do it before calling http's generic pre_dispatch
        // so that the per-route limit @route(..., max_content_length=x)
        // takes over.
        // request.httprequest.max_content_length = ICP.get_int(
        //     'web.max_file_upload_size', request.httprequest.max_content_length)
        let current = request.max_content_length();
        let limit = match icp
            .call(
                "get_int",
                &[v!("web.max_file_upload_size"), Value::from(current as i64)],
                &Object::new(),
            )
            .await?
        {
            Ret::Value(value) => value.to_i64().unwrap_or(current as i64),
            _ => current as i64,
        };
        request.set_max_content_length(limit.max(0) as u64);

        // request.dispatcher.pre_dispatch(rule, args)
        request.dispatcher()?.pre_dispatch(&request, &route, &route_args).await?;

        // verify the default language set in the context is valid,
        // otherwise fallback on the company lang, english or the first
        // lang installed
        // env = request.env if request.env.uid else request.env['base'].with_user(
        //     SUPERUSER_ID).env
        let lang_env = if env.uid() != 0 {
            env.clone()
        } else {
            // Python: `.with_user(SUPERUSER_ID)` — the port's Records has no
            // with_user; the elevation is the sudo flag (the lookup only
            // reads the installed languages).
            env.model("base").sudo(true).env().clone()
        };
        // request.update_context(lang=get_lang(env).code)
        let code = get_lang_code(&lang_env, None).await?;
        request.update_context(vals! {"lang": code})?;

        // Replace uid and lang placeholder by the current request.env.uid and
        // request.env.lang before checking the access.
        // Python: for every BaseModel path arg, re-bind it to the request env
        // (`args[key] = val.with_env(request.env)`) then `check_access('read')`
        // (the `handle_params_access_error` routing hook, a NotFound for the
        // public user or a missing record). The port's converters bind plain
        // ids, so there are no BaseModel args to rebind yet — when the model
        // converters return recordsets (unit http-routing), the loop goes
        // here over `route_args.path`.
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _dispatch(cls, endpoint)`: verify the route captcha, call
    /// the endpoint with the request params and flatten a qweb response.
    ///
    /// The port receives the routing dict of the endpoint; the endpoint call
    /// itself is inlined in dispatcher.rs::call_endpoint (unit http-dispatch),
    /// because a model method cannot return a `Response`.
    async fn _dispatch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let routing: Value = p.get("endpoint", Value::Object(Object::new()))?;
        p.done()?;
        let request = request_of("_dispatch")?;
        // captcha = endpoint.routing.get('captcha')
        let captcha = routing.get("captcha").cloned().unwrap_or(null);
        // Verify the captcha in case it was set on @http.route
        // https://httpwg.org/specs/rfc9110.html#safe.methods
        if captcha.is_truthy() && !SAFE_HTTP_METHODS.contains(&request.method().as_str()) {
            // request.env['ir.http']._verify_request_recaptcha_token(captcha)
            recs.call("_verify_request_recaptcha_token", &[captcha], &Object::new()).await?;
        }
        // Python: `result = endpoint(**request.params)`; a `Response` result
        // with `is_qweb` is flattened. The response cannot travel through
        // `Ret`: the integrator moves this tail into
        // dispatcher.rs::call_endpoint or adds a response hook.
        todo!("TODO(port): ir_http.py:483 endpoint(**request.params) + result.flatten() — inlined in dispatcher.rs::call_endpoint (unit http-dispatch)")
    }
}

odoo_orm::method! {
    /// `@classmethod _post_dispatch(cls, response)`: the dispatcher's
    /// post-dispatch step.
    async fn _post_dispatch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _response: Value = p.get("response", null)?;
        p.done()?;
        let _ = recs;
        // Python: `request.dispatcher.post_dispatch(response)` — the response
        // object cannot cross `Records::call`; serve_ir_http calls
        // `dispatcher.post_dispatch` directly (unit http-routing).
        todo!("TODO(port): ir_http.py:490 needs the Response object (unit http-routing wires serve_ir_http)")
    }
}

odoo_orm::method! {
    /// `@classmethod _post_logout(cls)`: a hook, empty in base.
    async fn _post_logout(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _handle_error(cls, exception)`: render the exception with
    /// the request's dispatcher.
    async fn _handle_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _exception: Value = p.get("exception", null)?;
        p.done()?;
        let _ = recs;
        // Python: `request.dispatcher.handle_error(exception)` returns the
        // error Response — the response cannot cross `Records::call`.
        todo!("TODO(port): ir_http.py:498 needs the Response object (unit http-dispatch handle_error)")
    }
}

odoo_orm::method! {
    /// `@classmethod _serve_fallback(cls)`: serve the attachment recorded for
    /// the request path, or None.
    async fn _serve_fallback(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let request = request_of("_serve_fallback")?;
        let env = request.env()?;
        // attach = model.sudo()._get_serve_attachment(request.httprequest.path)
        let attach = env
            .model("ir.attachment")
            .sudo(true)
            .call("_get_serve_attachment", &[v!(request.path())], &Object::new())
            .await?;
        let Ret::Records(attach) = attach else {
            return Err(OdooError::internal("ir.attachment._get_serve_attachment() did not return a recordset"));
        };
        if !attach.is_empty() {
            let store_fname = attach.get("store_fname").await?;
            let db_datas = attach.get("db_datas").await?;
            if store_fname.is_truthy() || db_datas.is_truthy() {
                // Python: `return attach._to_http_stream().get_response()` —
                // the stream belongs to ir.attachment (unit base-ir-attachment)
                // and the response cannot cross `Ret`.
                todo!("TODO(port): ir_http.py:505 attach._to_http_stream().get_response() — needs a response hook (integrator)")
            }
        }
        Ok(Ret::Value(null))
    }
}

odoo_orm::method! {
    /// `@classmethod _redirect(cls, location, code=303)`: a redirect response.
    async fn _redirect(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _location: String = p.get("location", String::new())?;
        let _code: i64 = p.get("code", 303)?;
        p.done()?;
        let _ = recs;
        // Python: `werkzeug.utils.redirect(location, code=code, Response=Response)`
        // — the construction is inlined in `Request::redirect`
        // (requestlib.rs, unit http-core), but a model method cannot return a
        // `Response` through `Ret` (docs/HTTP_DESIGN.md §4): serve_ir_http
        // needs a response hook to keep this override reachable.
        todo!("TODO(port): ir_http.py:510 needs a response hook (integrator)")
    }
}

odoo_orm::method! {
    /// `_generate_routing_rules(self, modules, converters)`: the routing rules
    /// of the given modules.
    ///
    /// Python imports `odoo.http.routing_map._generate_routing_rules`; the
    /// port's generator is `odoo_http::routing_map::generate_routing_rules(
    /// modules, False, converters)`, and its `(url, Route)` pairs cannot
    /// travel through `Ret` (the map building lives in odoo-http).
    async fn _generate_routing_rules(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _modules: Vec<String> = p.get("modules", Vec::new())?;
        let _converters: Value = p.get("converters", null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): ir_http.py:514 calls odoo_http::routing_map::generate_routing_rules(modules, False, converters) (unit http-routing)")
    }
}

odoo_orm::method! {
    /// `@api.ormcache('key', cache='routing') routing_map(self, key=None)`:
    /// the routing map of the installed modules, cached per key (website).
    async fn routing_map(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _key: Option<Value> = p.opt("key")?;
        p.done()?;
        let _ = recs;
        // Python builds the werkzeug Map here; the port builds and caches it
        // per database on the Application (`get_db_router`, unit
        // http-routing) because a model method cannot return the map.
        todo!("TODO(port): ir_http.py:517 the port builds the routing map in Application::get_db_router (unit http-routing)")
    }
}

odoo_orm::method! {
    /// `@api.autovacuum _gc_sessions(self)`: vacuum the session store.
    async fn _gc_sessions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // `if os.getenv("ODOO_SKIP_GC_SESSIONS"): return`
        if matches!(std::env::var("ODOO_SKIP_GC_SESSIONS"), Ok(value) if !value.is_empty()) {
            return Ok(Ret::None);
        }
        let max_lifetime =
            odoo_http::session::get_session_max_inactivity(Some(recs.env())).await?;
        odoo_http::session::session_store().vacuum(max_lifetime as f64);
        Ok(Ret::None)
    }
}

/// `odoo.tools.misc.get_lang(env, lang_code=None)`: the language of the
/// request, as its `code`.
///
/// `get_lang` itself is a `todo!()` in odoo-tools (it sits below the ORM);
/// here the base addon can make the dynamic calls, so the lookup is ported
/// against `res.lang`. The code is what `_pre_dispatch` needs
/// (`get_lang(env).code`); the full `LangData` shape is the tools port's.
async fn get_lang_code(env: &Environment, lang_code: Option<&str>) -> OdooResult<String> {
    let installed = env.model("res.lang").sudo(true).call("get_installed", &[], &Object::new()).await?;
    let Ret::Value(installed) = installed else {
        return Err(OdooError::internal("res.lang.get_installed() did not return a value"));
    };
    let langs: Vec<String> = installed
        .as_slice()
        .unwrap_or(&[])
        .iter()
        .filter_map(|pair| pair.idx(0).and_then(Value::as_str).map(str::to_string))
        .collect();
    // lang = 'en_US' if 'en_US' in langs else langs[0]
    let mut lang = if langs.iter().any(|code| code == "en_US") {
        "en_US".to_string()
    } else {
        langs.first().cloned().ok_or_else(|| {
            OdooError::internal("get_lang() needs at least one installed language")
        })?
    };
    if let Some(lang_code) = lang_code {
        if langs.iter().any(|code| code == lang_code) {
            lang = lang_code.to_string();
        } else if let Some(context_lang) = env.context().get("lang").and_then(Value::as_str) {
            if langs.iter().any(|code| code == context_lang) {
                lang = context_lang.to_string();
            } else {
                // env.user.with_context(lang='en_US').company_id.partner_id.lang
                let company_lang = env
                    .user()
                    .with_context(vals! {"lang": "en_US"})
                    .recs("company_id")
                    .await?
                    .recs("partner_id")
                    .await?
                    .get("lang")
                    .await?;
                if let Some(company_lang) = company_lang
                    .as_str()
                    .filter(|code| langs.iter().any(|installed| installed == code))
                {
                    lang = company_lang.to_string();
                }
            }
        }
    }
    // env['res.lang']._get_data(code=lang)
    let data = env.model("res.lang").call("_get_data", &[], &vals! {"code": lang}).await?;
    match data {
        Ret::Value(data) => Ok(data
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("en_US")
            .to_string()),
        // a res.lang recordset: read the field
        Ret::Records(langs) if !langs.is_empty() => {
            Ok(langs.get("code").await?.as_str().unwrap_or("en_US").to_string())
        }
        Ret::Records(_) => Ok("en_US".to_string()),
        Ret::None => Ok("en_US".to_string()),
    }
}

odoo_orm::method! {
    /// `@api.model _get_translations_for_webclient(self, modules, lang)`:
    /// the language parameters and the web translations of the given modules.
    async fn _get_translations_for_webclient(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let modules: Vec<String> = p.get("modules", Vec::new())?;
        let mut lang: Option<String> = p.opt("lang")?;
        p.done()?;
        if lang.is_none() {
            lang = recs.env().context().opt("lang")?;
        }
        let lang_arg = lang.clone().map(Value::from).unwrap_or(null);
        let lang_data = match recs
            .model("res.lang")
            .sudo(true)
            .call("_lang_get", &[lang_arg], &Object::new())
            .await?
        {
            Ret::Records(lang) => lang,
            _ => return Err(OdooError::internal("res.lang._lang_get() did not return a recordset")),
        };
        let lang_params = if lang_data.is_empty() {
            null
        } else {
            let mut params = Object::new();
            for key in ["name", "code", "direction", "date_format", "time_format", "grouping", "decimal_point", "thousands_sep"] {
                params.insert(key.into(), lang_data.get(key).await?);
            }
            params.insert("week_start".into(), lang_data.get("week_start").await?.to_i64().unwrap_or(0).into());
            Value::Object(params)
        };
        // the tuple return below carries `lang_params`; unreachable until the
        // translations gap is filled, so keep the binding read
        let _ = &lang_params;

        // Regional languages (ll_CC) must inherit/override their parent lang (ll), but this is
        // done server-side when the language is loaded, so we only need to load the user's lang.
        let mut translations_per_module = Object::new();
        for module in &modules {
            // Python: translations_per_module[module] =
            //     code_translations.get_web_translations(module, lang)
            let _ = module;
        }
        // odoo.tools.translate is not ported yet: the web translations are the gap.
        let _ = &mut translations_per_module;
        todo!("TODO(port): ir_http.py:563 uses code_translations.get_web_translations (unit tools-translate)")
    }
}

odoo_orm::method! {
    /// `@api.model _get_web_translations_modules(self)`: Return the modules
    /// whose translations are served to the web client when it doesn't ask for
    /// specific ones.
    async fn _get_web_translations_modules(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self.env.registry._init_modules.union(odoo.tools.config['server_wide_modules'])
        let mut modules: Vec<String> = recs.env().registry().init_modules.iter().cloned().collect();
        for module in &odoo::config::config().server_wide_modules {
            if !modules.contains(module) {
                modules.push(module.clone());
            }
        }
        modules.sort();
        Ok(Ret::Value(Value::from_vec(modules)))
    }
}

odoo_orm::method! {
    /// `@api.model _get_web_translations_lang(self, lang)`: Return ``lang`` if
    /// it is an installed language, ``None`` otherwise.
    ///
    /// Normalize the language with this method before calling
    /// ``_get_web_translations_hash``, so that the hash served by the
    /// translations endpoints and the one precomputed in the session info
    /// are computed on the same language.
    async fn _get_web_translations_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let lang: Option<String> = p.opt("lang")?;
        p.done()?;
        if let Some(lang) = &lang {
            let installed = recs.model("res.lang").sudo(true).call("get_installed", &[], &Object::new()).await?;
            let Ret::Value(installed) = installed else {
                return Err(OdooError::internal("res.lang.get_installed() did not return a value"));
            };
            let mut codes = Vec::new();
            if let Some(items) = installed.as_slice() {
                for item in items {
                    if let Some(code) = item.idx(0).and_then(Value::as_str) {
                        codes.push(code.to_string());
                    }
                }
            }
            if !codes.contains(lang) {
                return Ok(Ret::Value(null));
            }
        }
        Ok(Ret::Value(lang.map(Value::from).unwrap_or(null)))
    }
}

odoo_orm::method! {
    /// `@api.model @api.ormcache('frozenset(modules)', 'lang')
    /// _get_web_translations_hash(self, modules, lang)`: the hash of the web
    /// client's translation bundle.
    async fn _get_web_translations_hash(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let modules: Vec<String> = p.get("modules", Vec::new())?;
        let lang: Option<String> = p.opt("lang")?;
        p.done()?;
        let (translations, lang_params) = match recs
            .call(
                "_get_translations_for_webclient",
                &[Value::from_vec(modules), lang.clone().map(Value::from).unwrap_or(null)],
                &Object::new(),
            )
            .await?
        {
            Ret::Value(Value::Tuple(parts)) => (parts[0].clone(), parts[1].clone()),
            _ => return Err(OdooError::internal("_get_translations_for_webclient() did not return a tuple")),
        };
        let installed = recs.model("res.lang").sudo(true).call("get_installed", &[], &Object::new()).await?;
        let Ret::Value(installed) = installed else {
            return Err(OdooError::internal("res.lang.get_installed() did not return a value"));
        };
        let mut translation_cache = Object::new();
        translation_cache.insert("lang_parameters".into(), lang_params);
        translation_cache.insert("modules".into(), translations);
        translation_cache.insert("lang".into(), lang.map(Value::from).unwrap_or(null));
        translation_cache.insert(
            "multi_lang".into(),
            Value::from(installed.as_slice().is_some_and(|items| items.len() > 1)),
        );
        if recs.env().context().get("cache_translation_data").is_some_and(Value::is_truthy) {
            // put in the transactional cache
            let mut cache = recs.env().cr().cache.lock().expect("cursor cache mutex");
            cache.insert("translation_data".into(), Value::Object(translation_cache.clone()));
        }
        // hashlib.sha1(json.dumps(translation_cache, sort_keys=True,
        // default=json_default).encode()).hexdigest()
        let sorted = sort_keys(&Value::Object(translation_cache));
        let json = odoo_tools::json::scriptsafe.dumps(&sorted);
        Ok(Ret::Value(sha1_hexdigest(json.as_str().as_bytes()).into()))
    }
}

odoo_orm::method! {
    /// `@api.model _get_cached_web_translations_hash(self, modules, lang)`:
    /// Return the result of ``_get_web_translations_hash`` if it is in
    /// the ormcache, an empty string otherwise.
    ///
    /// Computing the hash requires building all the translations, which is
    /// too expensive to do while rendering a page. On a cold cache, the client
    /// gets no hash and asks the translations endpoint, which fills the cache.
    async fn _get_cached_web_translations_hash(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _modules: Vec<String> = p.get("modules", Vec::new())?;
        let _lang: Option<String> = p.opt("lang")?;
        p.done()?;
        let _ = recs;
        // Python: `self._get_web_translations_hash.__cache__.get_value(self,
        // modules, lang, cache_default='')` — the registry ormcache lookup
        // (`get_value` with a default) is not exposed by odoo-orm yet.
        todo!("TODO(port): ir_http.py:610 reads the ormcache of _get_web_translations_hash (unit orm-core cache API)")
    }
}

odoo_orm::method! {
    /// `@api.model _is_allowed_cookie(self, cookie_type)`: required cookies
    /// are always allowed, the others need a logged in user.
    async fn _is_allowed_cookie(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let cookie_type: String = p.get("cookie_type", String::new())?;
        p.done()?;
        if cookie_type == "required" {
            return Ok(Ret::Value(Value::from(true)));
        }
        // Python: `bool(self.env.user)`
        Ok(Ret::Value(Value::from(!recs.env().user().is_empty())))
    }
}

odoo_orm::method! {
    /// `@api.model _verify_request_recaptcha_token(self, action)`: verify the
    /// recaptcha token of the request; no-op in base (recaptcha enterprise
    /// addon overrides it).
    async fn _verify_request_recaptcha_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _action: String = p.get("action", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@classmethod _must_check_identity(cls) -> AuthRequirements`: Determine
    /// whether the current user session requires identity confirmation.
    async fn _must_check_identity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let request = request_of("_must_check_identity")?;
        let mut session = request.session();
        let mut device = odoo_http::session::get_device(&mut session, &request)?;
        // get_device may have created the device inside the session copy:
        // hand the session back (Python mutates it in place)
        request.set_session(session.clone());
        if device.trusted.is_some_and(std::convert::identity) {
            return Ok(Ret::Value(AuthRequirements::default().to_value()));
        }
        // If it is not an internal user or the feature is not activated, trust the device
        let env = request.env()?;
        let must_check_device = match env
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_bool", &[v!("base.session_check_device")], &Object::new())
            .await?
        {
            Ret::Value(value) => value.is_truthy(),
            _ => false,
        };
        // request.env.user._is_internal()
        let is_internal = match env.user().call("_is_internal", &[], &Object::new()).await? {
            Ret::Value(value) => value.is_truthy(),
            _ => false,
        };
        if !is_internal || !must_check_device {
            device.trusted = Some(true);
            write_back_device(&mut session, &device)?;
            session.set_is_dirty(true);
            request.set_session(session);
            return Ok(Ret::Value(AuthRequirements::default().to_value()));
        }
        // The current request is using an unknown device
        let requirements = AuthRequirements {
            check_identity: true,
            mfa: true,
            fingerprint_check: true,
            ..AuthRequirements::default()
        };
        Ok(Ret::Value(requirements.to_value()))
    }
}

/// Write a mutated device back into `session['_devices']`: Python mutates the
/// device dict in place (`device['trusted'] = True`), the port's `get_device`
/// hands back a copy and the keyed write-back helper of odoo-http is private.
fn write_back_device(session: &mut odoo_http::session::Session, device: &odoo_http::session::Device) -> OdooResult<()> {
    let devices = session
        .0
        .get_mut("_devices")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| OdooError::internal("session has no _devices dict"))?;
    for entry in devices.values_mut() {
        if entry.get("ip_address").and_then(Value::as_str) == Some(device.ip_address.as_str())
            && entry.get("user_agent").and_then(Value::as_str) == Some(device.user_agent.as_str())
        {
            *entry = Value::Object(device.to_object());
            return Ok(());
        }
    }
    Err(OdooError::internal("device not found in the session"))
}

odoo_orm::method! {
    /// `@classmethod _check_identity(cls, credential) -> CheckIdentityResult | None`:
    /// Verify the user's identity using the given credentials.
    /// Handles both single and multi-factor authentication flows depending on the
    /// current session state and configured timeout rules.
    ///
    /// :param dict credential: A dictionary containing authentication data. Must include
    ///     a "type" key (e.g., "password", "totp", "webauthn"). If empty, the method
    ///     returns the list of available authentication methods.
    /// :raises AccessDenied: if the credential type is not one of the user's enabled
    ///     authentication methods, or if the credential itself is invalid.
    async fn _check_identity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let credential: Value = p.get("credential", null)?;
        p.done()?;
        let request = request_of("_check_identity")?;
        let env = request.env()?;
        let user = env.user();
        // auth_methods = user._get_auth_methods()
        let auth_methods = match user.call("_get_auth_methods", &[], &Object::new()).await? {
            Ret::Value(methods) => methods
                .as_slice()
                .unwrap_or(&[])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>(),
            _ => return Err(OdooError::internal("res.users._get_auth_methods() did not return a list")),
        };
        let reauth_requirements = match self::_must_check_identity(recs, &[], &Object::new(), _cx).await? {
            Ret::Value(requirements) => requirements,
            _ => return Err(OdooError::internal("_must_check_identity() did not return a value")),
        };
        let first_fa_method = reauth_requirements
            .get("first_fa_method")
            .and_then(Value::as_str)
            .map(str::to_string);

        let mut auth_methods = auth_methods;
        // `if not credential:` — the available authentication methods
        if !credential.is_truthy() {
            if let Some(first_fa_method) = &first_fa_method {
                auth_methods.retain(|method| method != first_fa_method);
            }
            let user_id = user.ids()[0].to_value();
            let login = user.get("login").await?;
            let fingerprint_check = reauth_requirements.get("fingerprint_check").cloned().unwrap_or(null);
            let mut reply = Object::new();
            reply.insert("user_id".to_string(), user_id);
            reply.insert("login".to_string(), login);
            reply.insert(
                "auth_methods".to_string(),
                Value::from_vec(auth_methods.iter().map(String::as_str)),
            );
            reply.insert("fingerprint_check".to_string(), fingerprint_check);
            return Ok(Ret::Value(Value::Object(reply)));
        }

        let credential_type = credential.get("type").and_then(Value::as_str).map(str::to_string);
        // `if credential.get('type') not in auth_methods: raise AccessDenied()`
        match &credential_type {
            Some(credential_type) if auth_methods.contains(credential_type) => {}
            _ => return Err(OdooError::access_denied()),
        }
        // auth = user._check_credentials(credential, {"interactive": True})
        let auth = match user
            .call("_check_credentials", &[credential.clone()], &vals! {"interactive": true})
            .await?
        {
            Ret::Value(auth) => auth,
            _ => return Err(OdooError::internal("res.users._check_credentials() did not return a value")),
        };
        let mut session = request.session();
        let auth_method = auth.get("auth_method").and_then(Value::as_str).map(str::to_string);
        // User checked with the 2fa
        if first_fa_method.is_some() && first_fa_method != auth_method {
            session.pop("identity-check-1fa")?;
        }
        // User checked with the 1fa
        else if reauth_requirements.get("mfa").is_some_and(Value::is_truthy)
            && auth.get("mfa").and_then(Value::as_str) != Some("skip")
            && auth_methods.len() > 1
        {
            // session['identity-check-1fa'] = (time.time(), credential['type'])
            session.set(
                "identity-check-1fa",
                Value::Tuple(vec![Value::from(odoo_tools::profiler::real_time()), credential_type.clone().map(Value::from).unwrap_or(null)]),
            );
            let credential_type = credential_type.expect("checked above");
            auth_methods.retain(|method| *method != credential_type);
            request.set_session(session);
            let result = CheckIdentityResult { auth_methods: Some(auth_methods), mfa: Some(true) };
            return Ok(Ret::Value(result.to_value()));
        }
        // Use the same key as the one used for the `check_identity` wrapper
        session.set("identity-check-last", Value::from(odoo_tools::profiler::real_time()));
        // Mark the current device as trusted
        let mut device = odoo_http::session::get_device(&mut session, &request)?;
        device.trusted = Some(true);
        write_back_device(&mut session, &device)?;
        session.set_is_dirty(true);
        request.set_session(session);
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// `json.dumps(..., sort_keys=True)`: recursively sort the object keys.
fn sort_keys(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut sorted = Object::new();
            for key in keys {
                sorted.insert(key.clone(), sort_keys(&map[key]));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.iter().map(sort_keys).collect()),
        Value::Tuple(items) => Value::Tuple(items.iter().map(sort_keys).collect()),
        other => other.clone(),
    }
}

/// `hashlib.sha1(...).hexdigest()`.
fn sha1_hexdigest(data: &[u8]) -> String {
    use sha1::Digest;
    format!("{:x}", sha1::Sha1::digest(data))
}

/// The model classes of this unit, in the order of the Python files
/// (`ir_http.py`, `ir_profile.py`, `ir_profile_query.py`, `res_device.py`).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(IrHttp),
        Arc::new(ir_profile::IrProfile),
        Arc::new(ir_profile::BaseEnableProfilingWizard),
        Arc::new(ir_profile_query::IrProfileQuery),
        Arc::new(res_device::ResDeviceLog),
        Arc::new(res_device::ResDevice),
        Arc::new(res_device::ResSession),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    /// `Ret` has no `PartialEq`: extract the value for comparisons.
    fn ret_value(ret: Ret) -> Value {
        match ret {
            Ret::Value(value) => value,
            other => panic!("expected Ret::Value, got {other:?}"),
        }
    }

    /// A minimal single-threaded executor for the async fixtures (the futures
    /// of these tests never wait on I/O).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        loop {
            match future.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(output) => return output,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    #[test]
    fn is_valid_char_matches_unicodedata() {
        // letters and numbers are word characters
        assert!(IrHttp::_is_valid_char('a'));
        assert!(IrHttp::_is_valid_char('0'));
        assert!(IrHttp::_is_valid_char('é'));
        assert!(IrHttp::_is_valid_char('你'));
        // combining marks are allowed (they keep decomposed characters intact)
        assert!(IrHttp::_is_valid_char('\u{0301}')); // combining acute accent (Mn)
        // the underscore is excluded explicitly
        assert!(!IrHttp::_is_valid_char('_'));
        // everything else is replaced by a dash
        assert!(!IrHttp::_is_valid_char('^'));
        assert!(!IrHttp::_is_valid_char('☺'));
        assert!(!IrHttp::_is_valid_char('!'));
        assert!(!IrHttp::_is_valid_char(' '));
    }

    /// The docstring example of `_slugify_one`:
    /// `^h☺e$#!l(%l}o 你好& becomes h-e-l-l-o-你好`.
    #[test]
    fn slugify_one_docstring_example() {
        assert_eq!(IrHttp::_slugify_one("^h☺e$#!l(%l}o 你好&", None), "h-e-l-l-o-你好");
    }

    #[test]
    fn slugify_one_behaviour() {
        // already a slug: unchanged
        assert_eq!(IrHttp::_slugify_one("hello-world", None), "hello-world");
        // boundary dashes removed, inner dashes kept
        assert_eq!(IrHttp::_slugify_one("--hello--world--", None), "hello-world");
        // everything invalid: empty
        assert_eq!(IrHttp::_slugify_one("$$$***", None), "");
        assert_eq!(IrHttp::_slugify_one("", None), "");
        // uppercase lowered
        assert_eq!(IrHttp::_slugify_one("Hello World", None), "hello-world");
        // NFKC normalization of the input
        assert_eq!(IrHttp::_slugify_one("\u{FB01}ne", None), "fine"); // ﬁne → fine
        // max_length slices after collapsing (manual path)
        assert_eq!(IrHttp::_slugify_one("hello-world", Some(5)), "hello");
        assert_eq!(IrHttp::_slugify_one("hello", Some(100)), "hello");
    }

    #[test]
    fn slugify_without_path() {
        assert_eq!(IrHttp::_slugify("Hello World", None, false), "hello-world");
        // path=False never keeps a dot: it is an invalid character
        assert_eq!(IrHttp::_slugify("page.html", None, false), "page-html");
    }

    #[test]
    fn slugify_with_path() {
        // each segment slugified, empty segments dropped
        assert_eq!(IrHttp::_slugify("hello/world", None, true), "hello/world");
        assert_eq!(IrHttp::_slugify("a//b", None, true), "a/b");
        // a supported extension is preserved, the name is slugified without it
        assert_eq!(IrHttp::_slugify("page.html", None, true), "page.html");
        assert_eq!(IrHttp::_slugify("My Page.html", None, true), "my-page.html");
        // unsupported extensions are slugified like the rest
        assert_eq!(IrHttp::_slugify("file.php7", None, true), "file-php7");
        // the Python quirk kept: splitext runs on the whole value, so
        // `res[-1]` gets the slug of the full path without extension
        assert_eq!(IrHttp::_slugify("a/b.html", None, true), "a/a-b.html");
    }

    #[test]
    fn split_ext_matches_os_path() {
        assert_eq!(split_ext("page.html"), ("page", ".html"));
        assert_eq!(split_ext("/a/b.html"), ("/a/b", ".html"));
        assert_eq!(split_ext("noext"), ("noext", ""));
        // leading dots belong to the base
        assert_eq!(split_ext(".hidden"), (".hidden", ""));
        assert_eq!(split_ext("a/.hidden"), ("a/.hidden", ""));
        assert_eq!(split_ext("a.b.c"), ("a.b", ".c"));
    }

    #[test]
    fn slug_takes_the_tuple_id() {
        // the (id, name) tuple form
        assert_eq!(IrHttp::_slug(&Value::Tuple(vec![Value::from(42), v!("product-name")])), "42");
        // the recordset form is carried as the id value in the port
        assert_eq!(IrHttp::_slug(&Value::from(7)), "7");
    }

    #[test]
    fn unslug_parses_integers() {
        assert_eq!(IrHttp::_unslug("42"), Value::Tuple(vec![null, Value::from(42)]));
        assert_eq!(IrHttp::_unslug("-5"), Value::Tuple(vec![null, Value::from(-5)]));
        assert_eq!(IrHttp::_unslug(" 7 "), Value::Tuple(vec![null, Value::from(7)]));
        assert_eq!(IrHttp::_unslug("abc"), Value::Tuple(vec![null, null]));
        assert_eq!(IrHttp::_unslug(""), Value::Tuple(vec![null, null]));
    }

    #[test]
    fn extension_to_web_mimetypes_contents() {
        // the constant table of the Python file, as written there
        assert_eq!(
            EXTENSION_TO_WEB_MIMETYPES,
            &[
                (".css", "text/css"),
                (".less", "text/less"),
                (".scss", "text/scss"),
                (".js", "text/javascript"),
                (".xml", "text/xml"),
                (".csv", "text/csv"),
                (".html", "text/html"),
            ]
        );
    }

    /// The `_filter_domain` truth table over the `parse_url` helper.
    #[test]
    fn parse_host_netloc_matches_urllib3() {
        // netloc is host[:port], the scheme is dropped
        assert_eq!(
            parse_host_netloc("http://example.com:8042/over/there?name=ferret"),
            Some(("example.com".to_string(), "example.com:8042".to_string()))
        );
        assert_eq!(
            parse_host_netloc("//example.com"),
            Some(("example.com".to_string(), "example.com".to_string()))
        );
        // the host is lowercased, like urllib3 normalizes it
        assert_eq!(
            parse_host_netloc("//EXAMPLE.com"),
            Some(("example.com".to_string(), "example.com".to_string()))
        );
        // userinfo does not belong to the netloc
        assert_eq!(
            parse_host_netloc("//user@example.com:8069"),
            Some(("example.com".to_string(), "example.com:8069".to_string()))
        );
        // no authority at all: the LocationParseError case
        assert_eq!(parse_host_netloc("example.com"), None);
        assert_eq!(parse_host_netloc("http://"), None);
        assert_eq!(parse_host_netloc(""), None);
    }

    #[test]
    fn filter_domain_truth_table() {
        block_on(async {
            // same netloc: matching
            assert!(filter_domain(&v!("http://example.com:8069/"), "example.com:8069", false).await);
            assert!(filter_domain(&v!("example.com"), "example.com", false).await);
            // different port: no match, unless the port is ignored
            assert!(!filter_domain(&v!("example.com:8069"), "example.com:80", false).await);
            assert!(filter_domain(&v!("example.com:8069"), "example.com:80", true).await);
            // a subdomain does not match
            assert!(!filter_domain(&v!("sub.example.com"), "example.com", false).await);
            // an invalid domain matches nothing
            assert!(!filter_domain(&v!(""), "example.com", false).await);
            // a `//`-prefixed domain_name is prefixed again (`f'//{domain}'`),
            // the authority group matches empty, like urllib3's parse_url
            assert!(!filter_domain(&v!("example.com"), "//example.com", false).await);
        });
    }

    #[test]
    fn auth_requirements_value_shapes() {
        // the empty dict of the trusted-device branch
        assert_eq!(AuthRequirements::default().to_value(), v!({}));
        let requirements = AuthRequirements {
            check_identity: true,
            mfa: true,
            fingerprint_check: true,
            log_reason: Some("password expired".into()),
            ..AuthRequirements::default()
        };
        let value = requirements.to_value();
        assert_eq!(value.get("check_identity").map(Value::is_truthy), Some(true));
        assert_eq!(value.get("mfa").map(Value::is_truthy), Some(true));
        assert_eq!(value.get("fingerprint_check").map(Value::is_truthy), Some(true));
        assert_eq!(value.get("log_reason").and_then(Value::as_str), Some("password expired"));
        assert!(value.get("logout").is_none());
        assert!(value.get("first_fa_method").is_none());
    }

    #[test]
    fn check_identity_result_value_shapes() {
        assert_eq!(CheckIdentityResult::default().to_value(), v!({}));
        let result = CheckIdentityResult {
            auth_methods: Some(vec!["password".into(), "totp".into()]),
            mfa: Some(true),
        };
        let value = result.to_value();
        assert_eq!(
            value.get("auth_methods").and_then(Value::as_slice),
            Some(&[v!("password"), v!("totp")][..]),
        );
        assert_eq!(value.get("mfa").map(Value::is_truthy), Some(true));
    }

    #[test]
    fn sort_keys_matches_json_sort_keys() {
        let value = v!({"b": 1, "a": v!({"d": 2, "c": 3}), "list": v!([v!({"z": 1, "y": 2})])});
        let sorted = sort_keys(&value);
        let object = sorted.as_object().unwrap();
        let keys: Vec<&str> = object.keys().map(String::as_str).collect();
        assert_eq!(keys, ["a", "b", "list"]);
        let nested = object["a"].as_object().unwrap();
        let nested_keys: Vec<&str> = nested.keys().map(String::as_str).collect();
        assert_eq!(nested_keys, ["c", "d"]);
        let list = sorted.get("list").and_then(Value::as_slice).unwrap();
        let inner = list[0].as_object().unwrap();
        let inner_keys: Vec<&str> = inner.keys().map(String::as_str).collect();
        assert_eq!(inner_keys, ["y", "z"]);
    }

    #[test]
    fn sha1_hexdigest_is_known() {
        // hashlib.sha1(b"").hexdigest()
        assert_eq!(
            sha1_hexdigest(b""),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        // hashlib.sha1(b"abc").hexdigest()
        assert_eq!(
            sha1_hexdigest(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }

    /// Add `method` to the chain of its name (`first`: the most-derived end).
    fn chain_push(chains: &mut Vec<(String, Vec<Method>)>, method: Method, first: bool) {
        if let Some((_, bucket)) = chains.iter_mut().find(|(name, _)| *name == method.name) {
            if first {
                bucket.insert(0, method);
            } else {
                bucket.push(method);
            }
        } else {
            chains.push((method.name.to_string(), vec![method]));
        }
    }

    /// A fixture class composed from a `ModelDef`: its fields and methods,
    /// plus the BaseModel method chains (the field access and dispatch resolve
    /// through them without a database).
    fn fixture_class(model: &(impl ModelDef + ?Sized)) -> Arc<odoo_orm::model_class::ModelClass> {
        let meta = model.meta();
        let name = meta.name.clone().expect("fixture model has a _name");
        let log_access = meta.log_access;
        let mut class = odoo_orm::model_class::ModelClass::new(name.clone(), meta);
        let mut fields: Vec<odoo_orm::fields::FieldDef> = Vec::new();
        fields.push(odoo_orm::fields::FieldDef::id());
        if log_access {
            // the log-access columns the composition of a defining class adds
            // (models.py:304-313)
            fields.extend(odoo_orm::model_classes::magic_log_access_fields());
        }
        fields.extend(model.fields());
        for mut field in fields {
            // the composition step of the registry (fields.rs): the field
            // carries its model name (the cache keys are per model)
            let field_name = field.name.clone();
            field.setup_attrs(&name, &field_name);
            class.fields.insert(field.name.clone(), field);
        }
        // the base chains are the last implementations of the MRO; the unit's
        // methods are the most-derived ones
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            chain_push(&mut chains, method, false);
        }
        for method in model.methods() {
            chain_push(&mut chains, method, true);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        Arc::new(class)
    }

    /// `_is_allowed_cookie`: required cookies always allowed, the others
    /// follow the logged in user.
    #[test]
    fn is_allowed_cookie() {
        block_on(async {
            let mut registry = Registry::init("test_db_cookies", Vec::new());
            registry.set_model("ir.http", fixture_class(&IrHttp));
            let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
            users.fields.insert("id".into(), FieldDef::id());
            registry.set_model("res.users", Arc::new(users));
            let env = Environment::null_cursor(Arc::new(registry));
            let recs = env.model("ir.http");

            let ret = recs.call("_is_allowed_cookie", &[v!("required")], &Object::new()).await.unwrap();
            assert_eq!(ret_value(ret), Value::from(true));

            // `bool(self.env.user)`: the truthiness of the browsed recordset
            let ret = recs.call("_is_allowed_cookie", &[v!("tracking")], &Object::new()).await.unwrap();
            assert_eq!(ret_value(ret), Value::from(true));
        });
    }

    /// `_sanitize_cookies` and `_post_logout` are `pass` bodies; the recaptcha
    /// check of base returns None.
    #[test]
    fn empty_hooks() {
        block_on(async {
            let mut registry = Registry::init("test_db_hooks", Vec::new());
            registry.set_model("ir.http", fixture_class(&IrHttp));
            let env = Environment::null_cursor(Arc::new(registry));
            let recs = env.model("ir.http");

            let ret = recs.call("_sanitize_cookies", &[v!({"a": 1})], &Object::new()).await.unwrap();
            assert!(matches!(ret, Ret::None));
            let ret = recs.call("_post_logout", &[], &Object::new()).await.unwrap();
            assert!(matches!(ret, Ret::None));
            let ret = recs
                .call("_verify_request_recaptcha_token", &[v!("login")], &Object::new())
                .await
                .unwrap();
            assert!(matches!(ret, Ret::None));
        });
    }

    /// The pure slug helpers are reachable through the model calling
    /// convention as well.
    #[test]
    fn slug_methods_through_the_model() {
        block_on(async {
            let mut registry = Registry::init("test_db_slug", Vec::new());
            registry.set_model("ir.http", fixture_class(&IrHttp));
            let env = Environment::null_cursor(Arc::new(registry));
            let recs = env.model("ir.http");

            let ret = recs.call("_slugify", &[v!("Hello World")], &vals! {"path": true}).await.unwrap();
            let Ret::Value(slug) = ret else { panic!("expected a value") };
            assert_eq!(slug.as_str(), Some("hello-world"));

            let ret = recs.call("_unslug", &[v!("42")], &Object::new()).await.unwrap();
            let Ret::Value(Value::Tuple(parts)) = ret else { panic!("expected a tuple") };
            assert_eq!(parts[1].as_i64(), Some(42));
        });
    }
}
