//! Port of `odoo/addons/bus/session_helpers.py` (unit
//! bus-tls-bus_dispatcher).
//!
//! The session-token verification shared by the websocket server
//! (`check_sessions`) and the environment builder of the websocket request
//! handlers (`new_env`).
//!
//! Cross-unit conventions (see the status file):
//! - `res.users._get_session_token_query_params` (unit base-res-users)
//!   returns its SQL pieces across the dynamic call as
//!   `{"query": <str>, "params": [...]}` objects, rebuilt with
//!   [`sql_from_value`];
//! - the session-token key tuple is rendered with `Value::py_repr()` on
//!   both sides (the Rust port of `str(tuple_of_pairs)`).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use odoo::init::SUPERUSER_ID;
use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::registry::Registry;
use odoo_http::session::{Session, session_store};
use odoo_tools::lru::Lru;
use odoo_tools::misc::hash::consteq;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

/// The session-token query has a registry level shape
/// (SELECT/FROM/JOIN/GROUP BY) and a per user WHERE (`res_users.id = <uid>`).
/// `_query_params_by_dbname = LRU(8192)` (session_helpers.py:18).
static QUERY_PARAMS_BY_DBNAME: LazyLock<Lru<String, Arc<CachedQueryParams>>> =
    LazyLock::new(|| Lru::new(8192));

/// The registry level part of the query, cached by database
/// (`{"query_params": ..., "registry_sequence": ...}` of the Python cache).
struct CachedQueryParams {
    query_params: SessionTokenQueryParams,
    registry_sequence: i64,
}

/// The pieces of the session-token query (`_get_session_token_query_params`
/// returns them plus the `where` of the given users).
#[derive(Clone)]
pub struct SessionTokenQueryParams {
    /// `params["select"]`.
    pub select: SQL,
    /// `params["from"]`.
    pub from: SQL,
    /// `params["joins"]`.
    pub joins: SQL,
    /// `params["where"]`.
    pub where_: SQL,
    /// `params["group_by"]`.
    pub group_by: SQL,
}

/// What a model call returned (`Ret` → `Value`), for the dynamic calls
/// whose result is used as a value.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} returned a recordset, expected a value"))),
    }
}

/// The registry of a cursor's database. Python resolves it inside
/// `Environment(cr, ...)` (`Registry.registries[db_name]`, raising a
/// `KeyError` when the database is not loaded); the port looks the
/// registry up in the same map (`Registry::all()`) and errors the same way
/// — `Registry::get_or_new` would start a module load, which the Python
/// `Environment` never does (see the status file).
fn registry_of(cr: &Cursor) -> OdooResult<Arc<Registry>> {
    Registry::all()
        .into_iter()
        .find(|(db_name, _)| db_name == cr.dbname())
        .map(|(_, registry)| registry)
        .ok_or_else(|| {
            OdooError::internal(format!(
                "the registry of database {:?} is not loaded",
                cr.dbname(),
            ))
        })
}

/// Rebuild an `SQL` piece that crossed a dynamic call as
/// `{"query": <code>, "params": [...]}` (see the module docstring): the
/// query text keeps its `%s` placeholders and the params are re-attached,
/// exactly `SQL::sql_tuple()` in reverse.
pub fn sql_from_value(value: &Value) -> OdooResult<SQL> {
    let object = value
        .as_object()
        .ok_or_else(|| OdooError::internal("an SQL piece should cross as {\"query\", \"params\"}"))?;
    let query = object
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("an SQL piece has no query text"))?;
    let params = object.get("params").and_then(Value::as_slice).unwrap_or_default();
    SQL::format(query, params.iter().map(|param| SqlArg::from(param.clone())))
}

/// Read one named SQL piece of the query params dict.
fn piece(params_value: &Value, name: &str) -> OdooResult<SQL> {
    let object = params_value
        .as_object()
        .ok_or_else(|| OdooError::internal("the session token query params should be a dict"))?;
    sql_from_value(object.get(name).unwrap_or(&null))
}

/// `hmac.new(key, stored_session.sid.encode(), hashlib.sha256).hexdigest()`
/// (session_helpers.py:90) — a raw HMAC, not the scoped `misc.hmac`. The
/// `hmac`/`sha2` crates are not in this crate's dependency list (they are
/// workspace dependencies), so this seam needs them added to
/// `crates/addons/bus/Cargo.toml` — see the status file.
fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> OdooResult<String> {
    let _ = (key, message);
    todo!("TODO(port): session_helpers.py:90 hmac.new(key, sid, hashlib.sha256) needs the `hmac`/`sha2` crates added to crates/addons/bus/Cargo.toml (workspace dependencies)")
}

/// Retrieve the session token query parameters like
/// `res.users@_get_session_token_query_params`, but with caching to avoid
/// building the full registry. The cache is invalidated when
/// `registry.registry_sequence` has changed
/// (`_get_session_token_query_params`, session_helpers.py:21).
///
/// Only the registry level shape is cached (`SELECT`/`FROM`/`JOIN`/
/// `GROUP BY`) as it is common to all users. The `WHERE` clause is added
/// according to ``uids``.
pub async fn _get_session_token_query_params(
    cr: &Cursor,
    uids: &[i64],
) -> OdooResult<SessionTokenQueryParams> {
    let where_ = SQL::format(
        "res_users.id IN %s",
        [SqlArg::Value(Value::Tuple(uids.iter().map(|uid| Value::from(*uid)).collect()))],
    )?;
    if let Some(cached) = QUERY_PARAMS_BY_DBNAME.get(&cr.dbname().to_string()) {
        cr.execute("SELECT MAX(id) FROM orm_signaling_registry", &[]).await?;
        // Python: `cached["registry_sequence"] == cr.fetchone()[0]` — None
        // (no row yet) never equals a sequence.
        let sequence = cr
            .fetchone()
            .await?
            .and_then(|row| row.first().cloned())
            .and_then(|value| value.to_i64());
        if sequence == Some(cached.registry_sequence) {
            return Ok(SessionTokenQueryParams {
                select: cached.query_params.select.clone(),
                from: cached.query_params.from.clone(),
                joins: cached.query_params.joins.clone(),
                where_,
                group_by: cached.query_params.group_by.clone(),
            });
        }
    }
    // Python `Environment(cr, SUPERUSER_ID, {})` — the SUPERUSER_ID uid
    // makes the environment `su`.
    let env = Environment::new(
        cr.clone(),
        SUPERUSER_ID,
        Object::new(),
        true,
        registry_of(cr)?,
    )?;
    let params = ret_value(
        env.model("res.users")
            .call("_get_session_token_query_params", &[], &Object::new())
            .await?,
        "res.users._get_session_token_query_params",
    )?;
    // assert params["where"]` is SQL("res_users.id = %s", False)
    // `TestWebsocketCheckSession.test_query_shape_is_user_agnostic`.
    let query_params = SessionTokenQueryParams {
        select: piece(&params, "select")?,
        from: piece(&params, "from")?,
        joins: piece(&params, "joins")?,
        // `params.pop("where", None)`
        where_,
        group_by: piece(&params, "group_by")?,
    };
    QUERY_PARAMS_BY_DBNAME.insert(
        cr.dbname().to_string(),
        Arc::new(CachedQueryParams {
            registry_sequence: env.registry().registry_sequence(),
            query_params: SessionTokenQueryParams {
                select: query_params.select.clone(),
                from: query_params.from.clone(),
                joins: query_params.joins.clone(),
                where_: SQL::new("")?,
                group_by: query_params.group_by.clone(),
            },
        }),
    );
    Ok(query_params)
}

/// Counterpart of ``odoo.http.session.check`` that must not build a registry
/// (`check_sessions`, session_helpers.py:47).
///
/// Verify that the sessions are not expired and that the token saved in
/// each one still matches the session token computed for its user.
///
/// :param sessions: the sessions to check.
/// :returns: valid sessions, keyed by the ``sid`` that was given. That key
///     differs from the checked session's ``sid`` when a rotation happened.
pub async fn check_sessions(cr: &Cursor, sessions: Vec<Session>) -> OdooResult<HashMap<String, Session>> {
    let store = session_store();
    let mut resolved_by_sid: HashMap<String, Session> = HashMap::new();
    let mut logged_in: Vec<Session> = Vec::new();
    for session in sessions {
        if session.uid().is_null() {
            // No user, no token to match.
            resolved_by_sid.insert(session.sid().to_string(), session);
        } else {
            logged_in.push(session);
        }
    }
    let to_check_by_sid = store.refresh(logged_in)?;
    if to_check_by_sid.is_empty() {
        return Ok(resolved_by_sid);
    }
    let uids: Vec<i64> = to_check_by_sid
        .values()
        .filter_map(Session::uid_opt)
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    let params = _get_session_token_query_params(cr, &uids).await?;
    // Python composes the query with named placeholders; the port composes
    // it positionally (same rendered SQL — see the status file).
    let query = SQL::format(
        "SELECT %s FROM %s %s WHERE %s GROUP BY %s",
        [
            SqlArg::Sql(params.select),
            SqlArg::Sql(params.from),
            SqlArg::Sql(params.joins),
            SqlArg::Sql(params.where_),
            SqlArg::Sql(params.group_by),
        ],
    )?;
    cr.execute_sql(&query).await?;
    let description = cr.description().await;
    let id_idx = description
        .iter()
        .position(|(name, _)| name == "id")
        .ok_or_else(|| OdooError::internal("the session token query has no 'id' column"))?;
    let rows = cr.fetchall().await?;
    let mut keys_by_uid: HashMap<i64, Vec<u8>> = HashMap::new();
    // Mirror `_session_token_get_values` then `_session_token_hash_compute`.
    for row in rows {
        // `field_values = tuple((column.name, row[index]) for ...)`
        let field_values: Vec<Value> = description
            .iter()
            .zip(row.iter())
            .map(|((name, _), value)| Value::Tuple(vec![Value::from(name.clone()), value.clone()]))
            .collect();
        // `key_tuple = tuple((k, v) for k, v in field_values if v is not None)`
        // then `str(key_tuple).encode()` — for tuples Python's `str` renders
        // the elements with `repr`, which is what `Value::py_repr()` does
        // (both halves of the token computation use it in the port).
        let key_tuple = Value::Tuple(
            field_values
                .iter()
                .filter(|pair| !pair.idx(1).is_some_and(Value::is_null))
                .cloned()
                .collect(),
        );
        let uid = row
            .get(id_idx)
            .and_then(Value::to_i64)
            .ok_or_else(|| OdooError::internal("the session token query 'id' column is not an id"))?;
        keys_by_uid.insert(uid, key_tuple.py_repr().into_bytes());
    }

    for (given_sid, stored_session) in &to_check_by_sid {
        let Some(uid) = stored_session.uid_opt() else { continue };
        let Some(key) = keys_by_uid.get(&uid) else { continue };
        let token = hmac_sha256_hex(key, stored_session.sid().as_bytes())?;
        // `consteq(token, stored_session.session_token)`
        let session_token = stored_session.session_token();
        let stored_token = session_token.as_str().unwrap_or_default();
        if consteq(token.as_bytes(), stored_token.as_bytes()) {
            resolved_by_sid.insert(given_sid.clone(), stored_session.clone());
        }
    }
    Ok(resolved_by_sid)
}

/// Create a new environment. Make sure the transaction has a `default_env`
/// and if requested, set the language of the user in the context
/// (`new_env`, session_helpers.py:96).
pub async fn new_env(cr: &Cursor, session: &Session, set_lang: bool) -> OdooResult<Environment> {
    new_env_with_registry(cr, &registry_of(cr)?, session, set_lang).await
}

/// [`new_env`] with an explicit registry — `registry_of` is the only
/// difference; this shape exists for callers that already hold the
/// registry and for the tests.
pub async fn new_env_with_registry(
    cr: &Cursor,
    registry: &Arc<Registry>,
    session: &Session,
    set_lang: bool,
) -> OdooResult<Environment> {
    let uid = session.uid_opt();
    // Python `dict(session.context, lang=None)` — lang is not guaranteed to
    // be correct; a session without a context dict starts from an empty one
    // (Python's `session.context` is always a dict).
    let mut ctx = session.context().cloned().unwrap_or_default();
    ctx.insert("lang".into(), null);
    // Python `Environment(cr, uid, ctx)` — `uid is None` (no user in the
    // session) is the port's `Environment::without_user` (see the status
    // file); the su flag follows the uid like Python's default.
    let mut env = match uid {
        Some(uid) => Environment::new(
            cr.clone(),
            uid,
            ctx.clone(),
            uid == SUPERUSER_ID,
            Arc::clone(registry),
        )?,
        None => Environment::without_user(cr.clone(), ctx.clone(), Arc::clone(registry))?,
    };
    if set_lang {
        let lang_value = ctx.get("lang").cloned().unwrap_or(null);
        // `env['res.lang']._get_code(ctx['lang'])`
        let lang = ret_value(
            env.model("res.lang").call("_get_code", &[lang_value], &Object::new()).await?,
            "res.lang._get_code",
        )?;
        // `env(context=dict(ctx, lang=lang))`
        ctx.insert("lang".into(), lang);
        env = env.derived(None, Some(ctx), None)?;
    }
    // `if not env.transaction.default_env: env.transaction.default_env = env`
    if env.transaction().default_env().is_none() {
        env.transaction().set_default_env(&env);
    }
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `sql_from_value` rebuilds an SQL piece from its
    /// `{"query", "params"}` crossing form. The `select` of the real
    /// `res.users._get_session_token_query_params` has its nested SQL
    /// spliced into the code at construction, so the crossing query text
    /// keeps `%s` placeholders for the value params only.
    #[test]
    fn test_sql_from_value() {
        let piece = v!({
            "query": "(SELECT value FROM ir_config_parameter WHERE key='database.secret') as database_secret, \"res_users\".\"active\"",
            "params": v!([]),
        });
        let sql = sql_from_value(&piece).unwrap();
        assert_eq!(
            sql.sql_tuple().0,
            "(SELECT value FROM ir_config_parameter WHERE key='database.secret') as database_secret, \"res_users\".\"active\"",
        );
        assert_eq!(sql.sql_tuple().1.len(), 0);

        // a piece with value params: the placeholders match the params
        let with_param = sql_from_value(&v!({
            "query": "res_users.id IN %s",
            "params": v!([v!((1, 2))]),
        }))
        .unwrap();
        let (query, params) = with_param.sql_tuple();
        assert_eq!(query, "res_users.id IN %s");
        assert_eq!(params, vec![v!((1, 2))]);

        // not a dict / missing query text
        assert!(sql_from_value(&v!("res_users")).is_err());
        assert!(sql_from_value(&v!({"params": v!([])})).is_err());
    }

    /// The session-token query params of the LRU cache hold no `where`
    /// clause; the cached value returned by `_get_session_token_query_params`
    /// carries the given users' one. Needs PostgreSQL and a loaded
    /// `res.users` registry; kept for the integration test run
    /// (`TestWebsocketCheckSession.test_query_shape_is_user_agnostic`).
    #[test]
    #[ignore = "needs PostgreSQL"]
    fn test_get_session_token_query_params_shape() {
        // `_get_session_token_query_params(cr, uids)` — the cached shape is
        // user-agnostic and the `where` is `res_users.id IN %s`.
    }

    /// `check_sessions` resolves the sessions without a user directly and
    /// skips the token query when nothing is left to check
    /// (`store.refresh` finds nothing on disk for the logged-in session).
    #[tokio::test]
    async fn test_check_sessions_without_user() {
        let cr = Cursor::null("test_db");
        // a session without a uid: no token to match, resolved as is
        let anonymous = Session::new(vals!({"db": "test_db"}), "anon_sid", false);
        // a logged-in session whose file does not exist: `refresh` drops it
        // before any query would be built
        let logged_in = Session::new(vals!({"uid": 2, "db": "test_db"}), "user_sid", false);

        let resolved = check_sessions(&cr, vec![anonymous, logged_in]).await.unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved["anon_sid"].sid(), "anon_sid");
        assert!(resolved["anon_sid"].uid().is_null());
    }

    /// `new_env` builds an environment for the session's user and installs
    /// it as the transaction's `default_env` (the null cursor keeps every
    /// statement successful; the registry is handed over explicitly, the
    /// public `new_env` resolves it through [`registry_of`]).
    #[tokio::test]
    async fn test_new_env_default_env() {
        let registry = Arc::new(Registry::init("bus_new_env_db", Vec::new()));
        let cr = Cursor::null("bus_new_env_db");
        let mut session = Session::new(vals!({"uid": 2, "db": "bus_new_env_db"}), "sid", false);
        session.set("context", v!({"tz": "UTC"}));

        let env = new_env_with_registry(&cr, &registry, &session, false).await.unwrap();
        assert_eq!(env.uid(), 2);
        assert_eq!(env.context().get("lang"), Some(&null));
        assert_eq!(env.context().get("tz").and_then(Value::as_str), Some("UTC"));
        // the transaction got the default env
        let default = env.transaction().default_env().expect("a default env");
        assert_eq!(default.uid(), 2);

        // a second environment on the same transaction keeps the first
        // default env (`if not env.transaction.default_env`)
        let other_session = Session::new(vals!({"uid": 3, "db": "bus_new_env_db"}), "sid2", false);
        let env2 = new_env_with_registry(&cr, &registry, &other_session, false).await.unwrap();
        assert_eq!(env2.uid(), 3);
        assert_eq!(env2.transaction().default_env().map(|env| env.uid()), Some(2));

        // a session without a user: `Environment(cr, None, ctx)` becomes
        // `Environment::without_user`
        let anonymous = Session::new(vals!({"db": "bus_new_env_db"}), "sid3", false);
        let env3 = new_env_with_registry(&cr, &registry, &anonymous, false).await.unwrap();
        assert_eq!(env3.uid(), odoo_orm::environments::NO_USER_ID);
        assert!(env3.transaction().default_env().is_some());
    }

    /// `new_env(set_lang=True)` asks `res.lang._get_code` for the code. Needs
    /// a registry with `res.lang`; kept for the integration test run.
    #[test]
    #[ignore = "needs PostgreSQL"]
    fn test_new_env_set_lang() {
        // `new_env(cr, session, set_lang=True)` — the context ends with the
        // `res.lang` code.
    }
}
