//! Port of `odoo/addons/base/models/res_users.py` lines 40, 92-137 -- the
//! `NO_GROUP_CHANGE_LOG` sentinel, the `_jsonable` helper and the
//! `check_identity` decorator (its decorated methods call
//! [`check_identity`] at the top of their body -- the port's equivalent of
//! the Python wrapper).

use serde_json::json;

use odoo::prelude::*;
use odoo_orm::prelude::*;

/// `NO_GROUP_CHANGE_LOG` (res_users.py:40): the sentinel Python puts in the
/// context (`context={'no_group_change_log': NO_GROUP_CHANGE_LOG}`) to skip
/// the group-change logging of `ResUsers.write`. The port's context values
/// are `Value`s and cannot hold a unique object, so no caller can set it and
/// `write` always logs (see the unit status file).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct NoGroupChangeLog;

/// `DEFAULT_LANG` (`odoo.http.session.DEFAULT_LANG`, imported at
/// res_users.py:25): the fallback language of `context_get`. Mirrored here
/// because `odoo-http` is not a dependency of this unit (unit http-session
/// owns the original).
pub const DEFAULT_LANG: &str = "en_US";

/// `_jsonable(o)` (res_users.py:92): whether `json.dumps` can serialize the
/// value. The JSON-able `Value` variants are the JSON ones; Python's
/// `bytes`, `datetime`/`date` and `timedelta` (the port's `Binary`, `Date`,
/// `Datetime` and `Timedelta`) raise `TypeError`.
pub fn jsonable(value: &Value) -> bool {
    !matches!(
        value,
        Value::Binary(_) | Value::Date(_) | Value::Datetime(_) | Value::Timedelta(_)
    )
}

/// `time.time()`: seconds since the epoch, as a float.
pub fn time_time() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `odoo.http.request`: the task-local request of the port lives in
/// odoo-http (`root::request_opt()`); the helpers below read it where the
/// Python code reads the `request` proxy.
pub(super) fn have_request() -> bool {
    odoo_http::root::request_opt().is_some()
}

/// `request.session.get('identity-check-last', 0)` -- the time of the last
/// identity check of the HTTP session.
async fn identity_check_last() -> OdooResult<f64> {
    let request = odoo_http::root::request_opt()
        .ok_or_else(|| OdooError::internal("no request bound (identity-check-last)"))?;
    Ok(request
        .session()
        .get("identity-check-last")
        .and_then(Value::to_f64)
        .unwrap_or(0.0))
}

/// `request.best_lang` when a request is active (`None` otherwise).
pub fn request_best_lang() -> Option<String> {
    odoo_http::root::request_opt().and_then(|request| request.best_lang())
}

/// `request.httprequest.environ['REMOTE_ADDR'] if request else 'n/a'` -- the
/// client address the login / password logs mention.
pub fn request_ip() -> String {
    odoo_http::root::request_opt().and_then(|request| request.remote_addr()).unwrap_or_else(|| "n/a".into())
}

/// `request.httprequest.remote_addr if request else 'n/a'` -- same value, the
/// form the group-change log uses (res_users.py:910).
pub fn request_remote_addr() -> String {
    odoo_http::root::request_opt().and_then(|request| request.remote_addr()).unwrap_or_else(|| "n/a".into())
}

/// `request.cookies.get('tz')` -- the browser-reported timezone of the login
/// request, if any. (`Request::cookies` is async since the `_sanitize_cookies`
/// hook runs on it.)
pub async fn request_cookie_tz() -> Option<String> {
    let request = odoo_http::root::request_opt()?;
    let cookies = request.cookies().await;
    cookies.get("tz").cloned()?.as_str().map(str::to_string)
}

/// `request.session.sid` -- the session id the session token guards
/// (res_users.py:385).
pub fn request_session_sid() -> String {
    odoo_http::root::request_opt().map(|request| request.session().sid().to_string()).unwrap_or_default()
}

/// `request.session.session_token = new_token` -- the write of
/// `_check_credentials` after a password-hash migration (res_users.py:386).
pub fn session_set_session_token(token: &Value) {
    let Some(request) = odoo_http::root::request_opt() else { return };
    let mut session = request.session();
    session.set_session_token(token.clone());
    request.set_session(session);
}

/// The `check_identity` decorator (res_users.py:97): the wrapped method is an
/// *action method* that requires the identity (password) to have been checked
/// in the last 10 minutes; when it has not, the decorated method does not run
/// and the `res.users.identitycheck` wizard action is returned instead
/// (`Some`), so the caller must run its body only on `None`:
///
/// ```ignore
/// if let Some(action) = check_identity(recs, "api_key_wizard", args, kwargs).await? {
///     return Ok(Ret::Value(action));
/// }
/// // ... the body of the decorated method
/// ```
pub async fn check_identity(
    recs: &Records,
    fn_name: &'static str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Option<Value>> {
    // res_users.py:107: outside of an interactive context the decorator
    // refuses to run
    if !have_request() {
        return Err(OdooError::user("This method can only be accessed over HTTP"));
    }

    // res_users.py:110: the identity has been checked in the last 10 minutes
    if identity_check_last().await? > time_time() - 10.0 * 60.0 {
        return Ok(None);
    }

    // res_users.py:114: create the identity-check wizard with the json'd
    // request -- [context (jsonable keys only), model name, ids, method name,
    // args, kwargs]
    let mut context = Value::object();
    for (key, value) in recs.env().context() {
        if jsonable(value) {
            context.insert(key.clone(), value.clone());
        }
    }
    let ids: Vec<Value> = recs.ids().iter().map(Id::to_value).collect();
    let request = json!([
        context.to_json(),
        recs.model_name(),
        ids,
        fn_name,
        args,
        kwargs,
    ]);
    let wizard = recs
        .sudo(true)
        .model("res.users.identitycheck")
        .call("create", &[v!([v!({"request": request.to_string()})])], &Object::new())
        .await?;
    let wizard_id = match wizard {
        Ret::Records(wizard) => wizard.id()?.to_value(),
        _ => return Err(OdooError::internal("res.users.identitycheck.create did not return a recordset")),
    };
    Ok(Some(v!({
        "type": "ir.actions.act_window",
        "res_model": "res.users.identitycheck",
        "res_id": wizard_id,
        "name": "Access Control",
        "target": "new",
        "views": v!([v!([false, "form"])]),
        "context": v!({"dialog_size": "medium"}),
    })))
}
