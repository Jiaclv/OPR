//! Port of the decorators and the SFU/Twilio helpers of
//! `odoo/addons/mail/tools/discuss.py` (lines 26-51, 116-164).
//!
//! - `add_guest_to_context` decorates a function to extract the guest from
//!   the request; the guest is then available on the context of the current
//!   request. In the port the decorated thing is an
//!   [`odoo_http::routing_map::Handler`] (the controller method) or, for the
//!   model-method usage (`ir.websocket._subscribe`, `_update_mail_presence`),
//!   the [`add_guest_to_context_wrapper`] core the registration calls first;
//! - `mail_route(*route_args, **route_kwargs)` is the thin `route` wrapper
//!   that adds the guest context: the port takes the built [`Route`] and
//!   wraps its handler, the equivalent of `@route(...) @add_guest_to_context`;
//! - `get_twilio_credentials`, `get_sfu_url`, `get_sfu_key` and
//!   `get_derived_sfu_key` read the config parameters.

use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;

use odoo::prelude::*;

use odoo_http::requestlib::Request;
use odoo_http::routing_map::{BoxedHandler, Handler, Route, RouteArgs};
use odoo_orm::environments::Environment;
use odoo_orm::records::Records;
use odoo_tools::misc::hash::{hmac, HashFunction};

use super::shared::{param_bool, param_str, rec_ids_value, ret_to_recs};

/// `mail.guest._cookie_name` (mail_guest.py:37, `_cookie_name = 'dgid'`).
/// The port has no per-class attribute slot yet; this local copy stands in
/// until the mail.guest port exposes the class attributes (see the status
/// file).
const MAIL_GUEST_COOKIE_NAME: &str = "dgid";

/// `add_guest_to_context__wrapper(self, *args, **kwargs)` (discuss.py:33):
/// extract the guest from the request and make it available on the context
/// of the current request. The request is the one the port hands to the
/// handlers (the Python decorator reads the global `request`, or `wsrequest`
/// under the websocket — see the status file for the websocket half).
///
/// ``self_`` is the recordset the decorator rebinds
/// (`self = self.with_context(guest=guest)`, only for `models.BaseModel`
/// selves); controllers pass `None`. Returns the possibly rebound recordset.
pub async fn add_guest_to_context_wrapper(
    req: &Request,
    self_: Option<&Records>,
) -> OdooResult<Option<Records>> {
    // Python: `req = request or wsrequest` — a handler of the port is always
    // called with a request, so the `NotImplementedError` branch for "no
    // request at all" has no case left here (see the status file).
    let env = req.env()?;
    let token =
        req.cookies().await.get(MAIL_GUEST_COOKIE_NAME).cloned().unwrap_or(Value::Null);
    let guest_model = env.model("mail.guest");
    let guest = ret_to_recs(
        guest_model.call("_get_guest_from_token", &[token], &Object::new()).await?,
        &env,
        "mail.guest",
    )?;
    if !guest.is_empty() {
        let timezone = guest.get("timezone").await?;
        if !timezone.is_truthy() && !env.cr().is_readonly() {
            // Python: `timezone = req.env["mail.guest"]._get_timezone_from_request(req)`
            // — the request object cannot cross a dynamic call; the timezone
            // update waits for the mail.guest port to define the convention.
            todo!(
                "TODO(port): discuss.py:42 passes the Request to mail.guest._get_timezone_from_request (unit mail guest port)"
            );
        }
    }
    if !guest.is_empty() {
        // Python: `req.update_context(guest=guest)` — the guest recordset
        // crosses the context as its ids (contract §14).
        let guest_value = rec_ids_value(&guest)?;
        req.update_context(vals! {"guest": guest_value.clone()})?;
        if let Some(self_) = self_ {
            return Ok(Some(self_.with_context(vals! {"guest": guest_value})));
        }
    }
    Ok(self_.cloned())
}

/// `add_guest_to_context(func)` (discuss.py:26): decorate a function to
/// extract the guest from the request; the guest is then available on the
/// context of the current request.
///
/// The port wraps the route [`Handler`]: the guest is put on the request
/// context before the wrapped handler runs (the controller `self` is not a
/// recordset, so there is nothing to rebind for the HTTP usage).
pub fn add_guest_to_context(handler: Handler) -> Handler {
    Arc::new(move |req: &Request, args: RouteArgs| -> BoxedHandler<'_> {
        let handler = handler.clone();
        let req = req.clone();
        Box::pin(async move {
            add_guest_to_context_wrapper(&req, None).await?;
            handler(&req, args).await
        })
    })
}

/// `mail_route(*route_args, **route_kwargs)` (discuss.py:116): thin wrapper
/// around ``route`` that adds guest context. This decorator is equivalent to
/// applying, in order (Python decorators):
///
/// ```text
///     @route(*route_args, **route_kwargs)
///     @add_guest_to_context
/// ```
///
/// The port builds the [`Route`] first (the declarative equivalent of the
/// `route(...)` application) and wraps its handler.
pub fn mail_route(route: Route) -> Route {
    let mut route = route;
    route.handler = add_guest_to_context(route.handler);
    route
}

/// `get_twilio_credentials(env)` (discuss.py:132): to be overridable if we
/// need to obtain credentials from another source.
///
/// Returns `(account_sid, auth_token)` or `(None, None)` if Twilio is
/// disabled.
pub async fn get_twilio_credentials(
    env: &Environment,
) -> OdooResult<(Option<String>, Option<String>)> {
    let params = env.model("ir.config_parameter").sudo(true);
    if !param_bool(&params, "mail.use_call_server").await?
        || !param_bool(&params, "mail.use_twilio_rtc_servers").await?
    {
        return Ok((None, None));
    }
    let account_sid = param_str(&params, "mail.twilio_account_sid").await?;
    let auth_token = param_str(&params, "mail.twilio_account_token").await?;
    Ok((Some(account_sid), Some(auth_token)))
}

/// `get_sfu_url(env)` (discuss.py:145): the SFU URL from the settings or the
/// `ODOO_SFU_URL` environment variable, without its trailing slashes, or
/// `None`.
pub async fn get_sfu_url(env: &Environment) -> OdooResult<Option<String>> {
    let params = env.model("ir.config_parameter").sudo(true);
    let use_sfu_setting = param_bool(&params, "mail.use_call_server").await?
        && param_bool(&params, "mail.use_sfu_server").await?;
    let sfu_url: Option<String> = if use_sfu_setting {
        Some(param_str(&params, "mail.sfu_server_url").await?)
    } else {
        None
    };
    let sfu_url = match sfu_url {
        Some(url) if !url.is_empty() => Some(url),
        _ => std::env::var("ODOO_SFU_URL").ok(),
    };
    match sfu_url {
        Some(url) if !url.is_empty() => Ok(Some(url.trim_end_matches('/').to_string())),
        _ => Ok(None),
    }
}

/// `get_sfu_key(env)` (discuss.py:155): the SFU key from the settings or the
/// `ODOO_SFU_KEY` environment variable.
pub async fn get_sfu_key(env: &Environment) -> OdooResult<Option<String>> {
    let sfu_key =
        param_str(&env.model("ir.config_parameter").sudo(true), "mail.sfu_server_key").await?;
    if sfu_key.is_empty() {
        return Ok(std::env::var("ODOO_SFU_KEY").ok());
    }
    Ok(Some(sfu_key))
}

/// `get_derived_sfu_key(env, channel_id)` (discuss.py:162): the base64 of the
/// HMAC of the channel id, signed with the database secret of the superuser
/// environment.
pub async fn get_derived_sfu_key(env: &Environment, channel_id: &Value) -> OdooResult<String> {
    // Python: `hmac(env(su=True), "discuss-sfu-channel-key", channel_id)` —
    // the secret comes from `ir.config_parameter` of the su environment;
    // `odoo_tools::hash::hmac` signs `repr((scope, message))`, like Python.
    let su_env = env.derived(None, None, Some(true))?;
    let secret =
        param_str(&su_env.model("ir.config_parameter").sudo(true), "database.secret").await?;
    let digest =
        hmac("discuss-sfu-channel-key", channel_id, secret.as_bytes(), HashFunction::Sha256)?;
    Ok(BASE64_STANDARD.encode(digest.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::method::{Method, Ret};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    thread_local! {
        /// The `ir.config_parameter` table of the mock (per test thread, read
        /// at call time by the `get_bool` / `get_str` stand-ins).
        static PARAMS: std::cell::RefCell<Vec<(String, Value)>> =
            std::cell::RefCell::new(Vec::new());
    }

    fn param_lookup(key: &str) -> Option<Value> {
        PARAMS.with(|p| {
            p.borrow().iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
        })
    }

    fn get_bool_mock<'a>(
        _recs: &'a Records,
        args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut odoo_orm::method::MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        let key = args.first().and_then(Value::as_str).unwrap_or_default().to_string();
        Box::pin(async move {
            Ok(Ret::Value(param_lookup(&key).unwrap_or(Value::Bool(false))))
        })
    }

    fn get_str_mock<'a>(
        _recs: &'a Records,
        args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut odoo_orm::method::MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        let key = args.first().and_then(Value::as_str).unwrap_or_default().to_string();
        Box::pin(async move {
            // Python: `get_str` returns the string value or `''`
            let value = param_lookup(&key).unwrap_or(Value::Null);
            Ok(Ret::Value(Value::from(value.as_str().unwrap_or_default())))
        })
    }

    /// A registry with the models the helpers call: `ir.config_parameter`
    /// with the params of [`PARAMS`], `mail.guest` with an empty
    /// `_get_guest_from_token`.
    fn test_env(params: Vec<(&str, Value)>) -> Environment {
        PARAMS.with(|p| {
            *p.borrow_mut() =
                params.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
        });
        let mut registry = Registry::init("test_db_routes", Vec::new());
        let mut config = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        config.methods.insert(
            "get_bool".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("get_bool", get_bool_mock)])),
        );
        config.methods.insert(
            "get_str".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("get_str", get_str_mock)])),
        );
        registry.set_model("ir.config_parameter", Arc::new(config));
        let mut guest = ModelClass::new("mail.guest", ModelMeta::new("mail.guest"));
        guest.methods.insert(
            "_get_guest_from_token".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_get_guest_from_token",
                |_recs, _args, _kwargs, _cx| Box::pin(async { Ok(Ret::None) }),
            )])),
        );
        registry.set_model("mail.guest", Arc::new(guest));
        Environment::null_cursor(Arc::new(registry))
    }

    /// `get_twilio_credentials`: disabled without the settings, the
    /// credentials otherwise.
    #[tokio::test]
    async fn test_get_twilio_credentials() {
        let env = test_env(vec![]);
        assert_eq!(get_twilio_credentials(&env).await.unwrap(), (None, None));
        let env = test_env(vec![
            ("mail.use_call_server", Value::Bool(true)),
            ("mail.use_twilio_rtc_servers", Value::Bool(true)),
            ("mail.twilio_account_sid", Value::from("AC")),
            ("mail.twilio_account_token", Value::from("tok")),
        ]);
        assert_eq!(
            get_twilio_credentials(&env).await.unwrap(),
            (Some("AC".to_string()), Some("tok".to_string()))
        );
    }

    /// `get_sfu_url`: settings first, then the environment variable, then
    /// `None`; trailing slashes are stripped.
    #[tokio::test]
    async fn test_get_sfu_url() {
        let env = test_env(vec![]);
        std::env::set_var("ODOO_SFU_URL", "https://sfu.example/");
        assert_eq!(get_sfu_url(&env).await.unwrap().as_deref(), Some("https://sfu.example"));
        std::env::remove_var("ODOO_SFU_URL");
        assert_eq!(get_sfu_url(&env).await.unwrap(), None);
        let env = test_env(vec![
            ("mail.use_call_server", Value::Bool(true)),
            ("mail.use_sfu_server", Value::Bool(true)),
            ("mail.sfu_server_url", Value::from("https://sfu2.example//")),
        ]);
        assert_eq!(get_sfu_url(&env).await.unwrap().as_deref(), Some("https://sfu2.example"));
    }

    /// `get_sfu_key`: the setting wins over the environment variable.
    #[tokio::test]
    async fn test_get_sfu_key() {
        std::env::set_var("ODOO_SFU_KEY", "from-env");
        let env = test_env(vec![]);
        assert_eq!(get_sfu_key(&env).await.unwrap().as_deref(), Some("from-env"));
        let env = test_env(vec![("mail.sfu_server_key", Value::from("from-db"))]);
        assert_eq!(get_sfu_key(&env).await.unwrap().as_deref(), Some("from-db"));
        std::env::remove_var("ODOO_SFU_KEY");
        assert_eq!(get_sfu_key(&env).await.unwrap().as_deref(), Some("from-db"));
    }

    /// `get_derived_sfu_key`: the base64 of the HMAC of
    /// `repr(("discuss-sfu-channel-key", channel_id))` signed with the
    /// database secret.
    #[tokio::test]
    async fn test_get_derived_sfu_key() {
        let env = test_env(vec![("database.secret", Value::from("pw"))]);
        let key = get_derived_sfu_key(&env, &v!(42)).await.unwrap();
        let expected_digest =
            hmac("discuss-sfu-channel-key", &v!(42), b"pw", HashFunction::Sha256).unwrap();
        let expected = BASE64_STANDARD.encode(expected_digest.as_bytes());
        assert_eq!(key, expected);
        // another channel id gives another key
        let other = get_derived_sfu_key(&env, &v!(43)).await.unwrap();
        assert_ne!(key, other);
    }
}
