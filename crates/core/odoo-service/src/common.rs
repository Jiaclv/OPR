//! Port of `odoo/service/common.py` (unit: service-rpc).
//!
//! The "common" RPC service: `exp_login`, `exp_authenticate`, `exp_version`
//! and the method dispatch (`dispatch`). The per-request RPC information
//! Python keeps on `threading.current_thread()` (`url` here, `uid` /
//! `rpc_model_method` in `model.py`) lives in [`crate::model`].

use std::sync::Arc;

use once_cell::sync::Lazy;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::registry::Registry;

use crate::model::rpc_info;

/// `RPC_VERSION_1` (common.py:8): the information returned by `exp_version`.
pub static RPC_VERSION_1: Lazy<Value> = Lazy::new(|| {
    v!({
        "server_version": odoo::release::VERSION,
        "server_version_info": Value::from((
            odoo::release::VERSION_MAJOR,
            odoo::release::VERSION_MINOR,
            odoo::release::VERSION_MICRO,
            odoo::release::RELEASE_LEVEL,
            odoo::release::RELEASE_SERIAL,
        )),
        "server_serie": odoo::release::SERIES,
        "protocol_version": 1,
    })
});

/// `exp_login(db, login, password)` (common.py:15).
pub async fn exp_login(db: &str, login: &str, password: &str) -> OdooResult<Value> {
    exp_authenticate(db, login, password, None).await
}

/// `exp_authenticate(db, login, password, user_agent_env)` (common.py:18):
/// authenticate a user, returning its id, or `False` when the credentials are
/// refused.
pub async fn exp_authenticate(
    db: &str,
    login: &str,
    password: &str,
    user_agent_env: Option<Object>,
) -> OdooResult<Value> {
    // Python: `if not user_agent_env: user_agent_env = {}`
    let user_agent_env = user_agent_env.unwrap_or_default();
    // Python: `if hasattr(thread, 'url')` — the url is set by the HTTP layer
    // (requestlib.py:427) on the thread; the port keeps it in the task-local
    // RPC info.
    let url = rpc_info().url;

    let registry = Registry::get_or_new(db)?;
    // Python: `with Registry(db).cursor() as cr:` — commit on success, close
    // either way.
    let result = registry
        .cursor(false)
        .await?
        .autoclose(|cr| async move {
            exp_authenticate_with_cursor(&cr, &registry, login, password, user_agent_env, url).await
        })
        .await;
    match result {
        // Python: `except AccessDenied: return False`
        Err(e) if e.exception_type() == "AccessDenied" => Ok(v!(false)),
        other => other,
    }
}

/// The `with Registry(db).cursor() as cr:` body of `exp_authenticate`
/// (common.py:22-34):
///
/// 1. `env = odoo.api.Environment(cr, None, {})` (common.py:23) — the
///    environment without a user ([`odoo_orm::environments::Environment::without_user`]);
/// 2. `if hasattr(thread, 'url'):` (common.py:24-27) — with the request's
///    domain, `host_id = env["ir.http"]._get_host_id_from_domain(domain)` and
///    the environment is rebuilt with `{'host_id': host_id}` as context;
/// 3. `env.transaction.default_env = env` (common.py:29) — force the default
///    environment of the transaction;
/// 4. `credential = {'login': login, 'password': password, 'type': 'password'}`
///    then `env['res.users'].authenticate(credential, {**user_agent_env,
///    'interactive': False})['uid']` (common.py:31-32).
pub async fn exp_authenticate_with_cursor(
    cr: &Cursor,
    registry: &Arc<Registry>,
    login: &str,
    password: &str,
    user_agent_env: Object,
    url: Option<String>,
) -> OdooResult<Value> {
    use odoo_orm::method::Ret;
    // Python: `env = odoo.api.Environment(cr, None, {})`
    let mut env = odoo_orm::environments::Environment::without_user(cr.clone(), Object::new(), Arc::clone(registry))?;
    // Python: `if hasattr(thread, 'url'):`
    if let Some(domain) = url {
        let ret = env
            .model("ir.http")
            .call("_get_host_id_from_domain", &[v!(domain)], &Object::new())
            .await?;
        let host_id = match ret {
            Ret::Value(host_id) => host_id,
            Ret::None => null,
            Ret::Records(_) => return Err(OdooError::internal("_get_host_id_from_domain did not return a value")),
        };
        env = odoo_orm::environments::Environment::without_user(cr.clone(), vals! {"host_id": host_id}, Arc::clone(registry))?;
    }
    // Python: `env.transaction.default_env = env`  # force default_env
    env.transaction().set_default_env(&env);
    // Python: `credential = {'login': login, 'password': password, 'type': 'password'}`
    let credential = vals! {"login": login, "password": password, "type": "password"};
    // Python: `{**user_agent_env, 'interactive': False}`
    let mut env_info = Object::new();
    for (name, value) in user_agent_env.iter() {
        env_info.insert(name.clone(), value.clone());
    }
    env_info.insert("interactive".to_string(), Value::Bool(false));
    let ret = env
        .model("res.users")
        .call("authenticate", &[Value::Object(credential), Value::Object(env_info)], &Object::new())
        .await?;
    match ret {
        Ret::Value(result) => Ok(result.get("uid").cloned().unwrap_or(null)),
        _ => Err(OdooError::internal("res.users.authenticate did not return a value")),
    }
}

/// `exp_version()` (common.py:36): the version information of the server.
pub fn exp_version() -> Value {
    RPC_VERSION_1.clone()
}

/// `dispatch(method, params)` (common.py:39): dispatch a "common" service
/// call by method name (Python looks up `exp_<method>` in the module
/// globals; the port matches on the name).
pub async fn dispatch(method: &str, params: &[Value]) -> OdooResult<Value> {
    let exp_method_name = format!("exp_{method}");
    match method {
        "login" => {
            let [db, login, password] = params else {
                return Err(wrong_arity(&exp_method_name, 3, params.len()));
            };
            let db: String = String::from_value(db)?;
            let login: String = String::from_value(login)?;
            let password: String = String::from_value(password)?;
            exp_login(&db, &login, &password).await
        }
        "authenticate" => {
            let [db, login, password, user_agent_env] = params else {
                return Err(wrong_arity(&exp_method_name, 4, params.len()));
            };
            let db: String = String::from_value(db)?;
            let login: String = String::from_value(login)?;
            let password: String = String::from_value(password)?;
            let user_agent_env: Option<Object> = Option::from_value(user_agent_env)?;
            exp_authenticate(&db, &login, &password, user_agent_env).await
        }
        "version" => {
            if !params.is_empty() {
                return Err(wrong_arity(&exp_method_name, 0, params.len()));
            }
            Ok(exp_version())
        }
        _ => {
            // Python: `raise Exception("Method not found: %s" % method)`
            Err(OdooError::internal(format!("Method not found: {method}")))
        }
    }
}

/// The `TypeError` of a wrong-arity call (`g[exp_method_name](*params)`).
fn wrong_arity(exp_method_name: &str, expected: usize, got: usize) -> OdooError {
    OdooError::internal(format!(
        "{exp_method_name}() takes {expected} positional argument{} but {got} {} given",
        if expected == 1 { "" } else { "s" },
        if got == 1 { "was" } else { "were" },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rpc_version_1() {
        assert_eq!(RPC_VERSION_1.get("server_version").and_then(Value::as_str), Some(odoo::release::VERSION));
        // Python: `server_version_info` is the tuple (20, 0, 0, 'final', 0)
        assert_eq!(
            RPC_VERSION_1.get("server_version_info").map(Value::py_repr),
            Some("(20, 0, 0, 'final', 0)".to_string()),
        );
        assert_eq!(RPC_VERSION_1.get("server_serie").and_then(Value::as_str), Some("20.0"));
        assert_eq!(RPC_VERSION_1.get("protocol_version").and_then(Value::as_i64), Some(1));
    }

    #[test]
    fn test_exp_version() {
        assert_eq!(exp_version(), RPC_VERSION_1.clone());
    }

    #[tokio::test]
    async fn test_dispatch_version() {
        let version = dispatch("version", &[]).await.unwrap();
        assert_eq!(version.get("protocol_version").and_then(Value::as_i64), Some(1));
        // Python: `g[exp_method_name](*params)` raises TypeError on a wrong arity
        let err = dispatch("version", &[v!(1)]).await.unwrap_err();
        assert!(err.to_string().contains("exp_version() takes 0 positional arguments but 1 was given"), "{err}");
    }

    #[tokio::test]
    async fn test_dispatch_method_not_found() {
        let err = dispatch("nope", &[]).await.unwrap_err();
        assert!(err.to_string().contains("Method not found: nope"), "{err}");
    }

    #[tokio::test]
    async fn test_dispatch_login_arity() {
        let err = dispatch("login", &[v!("db"), v!("admin")]).await.unwrap_err();
        assert!(
            err.to_string().contains("exp_login() takes 3 positional arguments but 2 were given"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn test_dispatch_authenticate_arity() {
        let err = dispatch("authenticate", &[v!("db"), v!("admin"), v!("pw")]).await.unwrap_err();
        assert!(
            err.to_string().contains("exp_authenticate() takes 4 positional arguments but 3 were given"),
            "{err}"
        );
    }
}
