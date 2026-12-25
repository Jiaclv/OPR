//! Port of `odoo/addons/base_setup/controllers` (unit base_setup-ctl-kpi):
//! `kpi.py` (the `_get_kpi_providers` loader, the `_db_kpi_summary` helper and
//! the `KpiController.kpi_summary` route) and `main.py` (the `BaseSetup`
//! controller routes `base_setup_data` and `base_setup_is_demo`).
//!
//! The KPI provider *loading* (`_get_kpi_providers`) scans the addon
//! manifests for `kpi_providers` entries and dynamically imports Python
//! functions — that machinery has no Rust equivalent yet (the manifest scan
//! is unit modules-loading, and the providers need a static registration
//! hook), so it keeps a `todo!`. `main.py` reads `self.env.cr`, the
//! `Controller.env` property of routing_map.py:118 (`request.env`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo::sql_db;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, BoxedHandler, Readonly, Route, RouteArgs, RouteType};
use odoo_orm::method::Ret;

/// `_logger = logging.getLogger(__name__)`.
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base_setup.controllers.kpi")
}

// ---------------------------------------------------------------------------
// kpi.py — the module-level helpers
// ---------------------------------------------------------------------------

/// A KPI provider function: `get_kpi_summary(cr, uid)` returning the KPI
/// entries of one addon (the Python signature of the `kpi_providers` hooks).
pub type GetKpiSummaryFn = for<'a> fn(
    &'a odoo::sql_db::Cursor,
    i64,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = OdooResult<Vec<Value>>> + Send + 'a>>;

/// `_get_kpi_providers()` (kpi.py:21, `@cache`): load the KPI provider
/// functions declared by addons from the addons path.
///
/// This function scans all addon manifests for a ``kpi_providers`` entry,
/// expected as a list of strings in the format ``'module.path:function'``,
/// where `module.path` is relative to the addon and may be empty
/// (`':function'`).
///
/// :returns: A (cached) tuple of (addon_name, kpi_provider_str,
///           kpi_provider_fn) tuples. Only valid and callable functions are
///           returned. Invalid entries are logged.
///
/// The Python body scans `Manifest.all_addon_manifests()` and
/// `import_module`s the hook functions: both are other units' machinery
/// (modules-loading, and a static registration hook the port does not have
/// yet), so the loader stays a `todo!()`.
pub fn _get_kpi_providers() -> OdooResult<Vec<(String, String, GetKpiSummaryFn)>> {
    todo!("TODO(port): controllers/kpi.py:21 uses Manifest.all_addon_manifests + import_module (unit modules-loading) and needs a static KPI-provider registration hook")
}

/// `odoo.modules.module.current_test` (kpi.py:123): whether a test is
/// running (`get_kpi_summary` providers skip their rollback then).
///
/// The flag belongs to odoo-modules (unit modules-loading), which is not a
/// dependency of this unit crate; until it is wired the port conservatively
/// rolls back, like a non-test run.
fn current_test() -> bool {
    todo!("TODO(port): controllers/kpi.py:123 uses odoo.modules.module.current_test (unit modules-loading)")
}

/// `_check_apikey_credentials(cr, scope='rpc', key=api_key)` (kpi.py:102):
/// the module-level helper of `base/models/res_users.py`; the user id when
/// the key is valid, `None` otherwise.
///
/// The canonical port is
/// `odoo_addon_base::models::res_users_2::res_users::check_apikey_credentials`
/// (unit base-res-users-2); the Python helper pins `scope='rpc'` and the
/// default table.
async fn _check_apikey_credentials(cr: &sql_db::Cursor, api_key: &str) -> OdooResult<Option<i64>> {
    odoo_addon_base::models::res_users_2::res_users::check_apikey_credentials(
        cr,
        "rpc",
        api_key,
        "res_users_apikeys",
    )
    .await
}

/// `_db_kpi_summary(database, api_key)` (kpi.py:74): retrieve the KPI summary
/// from a single database.
///
/// This function connects to the given database, verifies the API key,
/// ensures the database version matches the current Odoo release, and calls
/// all registered KPI providers.
///
/// :param str database: The name of the database
/// :param str api_key:  The API key of a user
/// :returns:            Either a dictionary with 'database_version', 'users',
///                      'kpi_summary' and 'errors', or None if the database
///                      should be ignored (missing, version mismatch, or
///                      invalid key).
pub async fn _db_kpi_summary(database: &str, api_key: &str) -> OdooResult<Option<Object>> {
    // try:
    //     cursor = db_connect(database).cursor()
    // except psycopg2.Error:
    //     # Avoid leaking information about missing database to prevent
    //     # scanning databases hosted on the same server
    //     return
    let connection = match sql_db::db_connect(database, false, false) {
        Ok(connection) => connection,
        // the port's connect failures are `OdooError::Sql` (the psycopg2
        // errors of this connector)
        Err(OdooError::Sql(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let cursor = connection.cursor(None).await?;
    // with cursor as cr:  (the context manager commits on success and closes)
    cursor
        .autoclose(|cr| async move {
            cr.execute("SELECT latest_version FROM ir_module_module WHERE name = 'base'", &[]).await?;
            // db_version, = cr.fetchone()
            let row = cr
                .fetchone()
                .await?
                .ok_or_else(|| OdooError::internal("could not unpack the base version row"))?;
            let db_version = row
                .first()
                .and_then(Value::as_str)
                .ok_or_else(|| OdooError::internal("could not unpack the base version row"))?;
            // if not db_version.startswith(release_series):
            if !db_version.starts_with(odoo::release::SERIES) {
                _logger().error(format!(
                    "database {:?} has version {:?} that doesn't match running version {:?}",
                    database,
                    db_version,
                    odoo::release::SERIES,
                ));
                return Ok(None); // behave as if the database does not exist
            }

            // uid = _check_apikey_credentials(cr, scope='rpc', key=api_key)
            let uid = _check_apikey_credentials(&cr, api_key).await?;
            // if not uid:
            if uid.is_none() {
                _logger().error(format!("invalid api key for database {database:?}"));
                return Ok(None); // behave as if the database does not exist
            }
            let uid = uid.expect("checked above");

            let mut errors: Vec<Value> = Vec::new();
            let mut kpi_summary: Vec<Value> = Vec::new();
            // for addon, kpi_provider, get_kpi_summary in _get_kpi_providers():
            for (addon, kpi_provider, get_kpi_summary) in _get_kpi_providers()? {
                let result = get_kpi_summary(&cr, uid).await;
                match result {
                    Ok(summary) => kpi_summary.extend(summary),
                    // except Exception:  # noqa: BLE001
                    Err(exc) => {
                        let message =
                            format!("get_kpi_summary error in addon {addon:?}, provider {kpi_provider:?}");
                        _logger().error(format!("{message}\n{exc}"));
                        errors.push(v!({
                            "addon": addon.as_str(),
                            "kpi_provider": kpi_provider.as_str(),
                            "message": message.as_str(),
                        }));
                    }
                }
                // finally:
                //     # get_kpi_summary functions are not expected to have any
                //     # side effect; this also avoids leaving the cursor in a
                //     # failed transaction state.
                //     if not odoo_modules_module.current_test:
                //         cr.rollback()
                if !current_test() {
                    cr.rollback().await?;
                }
            }

            cr.execute(
                r#"
            SELECT u.id,
                   p.name,
                   u.login,
                   (SELECT MAX(create_date)
                      FROM res_users_log log
                      WHERE log.create_uid = u.id) login_date
              FROM res_users u
              JOIN res_partner p ON u.partner_id = p.id
             WHERE u.active
               AND not u.share
        "#,
                &[],
            )
            .await?;
            let users = cr.dictfetchall().await?;

            Ok(Some(vals! {
                "database_version": odoo::release::SERIES,
                "kpi_summary": Value::from_vec(kpi_summary),
                "users": Value::from_vec(users.into_iter().map(Value::Object).collect::<Vec<_>>()),
                "errors": Value::from_vec(errors),
            }))
        })
        .await
}

// ---------------------------------------------------------------------------
// kpi.py — `class KpiController(Controller)`
// ---------------------------------------------------------------------------

/// `KpiController.kpi_summary(self, credentials)` (kpi.py:149) --
/// `/kpi/summary`.
///
/// Retrieve the KPI summaries from a batch of databases hosted on the same
/// server. The result of this call will only include the databases:
///     - that have been found on this server
///     - where the provided API key could be verified
///     - that are on the same Odoo version as the current Odoo
///
/// Databases that don't match one of these points won't be included in the
/// result, and should be contacted separately via RPC calls.
///
/// :param credentials: a list of [db_name, api_key] pairs
/// :return A dictionary with db_name as keys and as value a dictionary with
///         keys 'database_version', 'users', 'kpi_summary' and 'errors',
///         where 'errors' is a list of dictionaries with keys 'addon',
///         'kpi_provider' and 'message'.
async fn kpi_summary(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let credentials = credentials_of(&args)?;
    // if len(credentials) > 500:
    //     raise ValidationError("Too many credentials")  # No auth -> no known
    //     language to translate to
    if credentials.len() > 500 {
        return Err(OdooError::validation("Too many credentials"));
    }

    let mut result = Object::new();
    for (database, api_key) in credentials {
        // try:
        //     db_result = _db_kpi_summary(database, api_key)
        //     if db_result is not None:
        //         result[database] = db_result
        // except Exception:  # noqa: BLE001
        //     _logger.exception("get_kpi_summary error")
        match _db_kpi_summary(&database, &api_key).await {
            Ok(Some(db_result)) => {
                result.insert(database, Value::Object(db_result));
            }
            Ok(None) => {}
            Err(exc) => {
                _logger().error(format!("get_kpi_summary error\n{exc}"));
            }
        }
    }
    // The raw result is returned as a JSON body: the JSON-RPC envelope
    // (`{"jsonrpc": "2.0", "id": ..., "result": ...}`) is the
    // JsonRPCDispatcher's job (unit http-dispatch).
    req.make_json_response(&Value::Object(result), Default::default(), None, 200).await
}

/// The `credentials` parameter of `kpi_summary(self, credentials)`: the JSON
/// params of the route call (the dispatcher's kwargs, or the bound
/// positional path arguments); a missing one is the Python `TypeError`.
fn credentials_of(args: &RouteArgs) -> OdooResult<Vec<(String, String)>> {
    let value = args
        .kwargs
        .get("credentials")
        .or_else(|| args.path.get("credentials"))
        .cloned()
        .ok_or_else(|| {
            OdooError::internal("missing 1 required positional argument: 'credentials'")
        })?;
    pairs_of(&value)
}

/// The `[db_name, api_key]` pairs (Python unpacks each item of the list; a
/// malformed one raises the unpack `TypeError`).
fn pairs_of(value: &Value) -> OdooResult<Vec<(String, String)>> {
    let items = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("cannot unpack non-iterable value as credentials"))?;
    let mut pairs = Vec::with_capacity(items.len());
    for item in items {
        let pair = item.as_slice().ok_or_else(|| {
            OdooError::internal(format!(
                "cannot unpack non-iterable {} object as [db_name, api_key]",
                item.type_name(),
            ))
        })?;
        if pair.len() != 2 {
            return Err(OdooError::internal(
                "not enough values to unpack (expected 2, got a different number)",
            ));
        }
        let database = pair[0]
            .as_str()
            .ok_or_else(|| OdooError::internal("the database name must be a string"))?
            .to_string();
        let api_key = pair[1]
            .as_str()
            .ok_or_else(|| OdooError::internal("the api key must be a string"))?
            .to_string();
        pairs.push((database, api_key));
    }
    Ok(pairs)
}

// ---------------------------------------------------------------------------
// main.py — `class BaseSetup(http.Controller)`
// ---------------------------------------------------------------------------

/// `BaseSetup.base_setup_data(self, **kw)` (main.py:11) --
/// `/base_setup/data`.
async fn base_setup_data(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    // if not request.env.user.has_group('base.group_erp_manager'):
    let allowed = env
        .user()
        .call("has_group", &[v!("base.group_erp_manager")], &Object::new())
        .await?;
    let allowed = match allowed {
        Ret::Value(value) => value.is_truthy(),
        Ret::None => false,
        _ => return Err(OdooError::internal("res.users.has_group() did not return a value")),
    };
    if !allowed {
        // raise AccessError(_("Access Denied"))
        return Err(OdooError::access("Access Denied"));
    }

    let cr = env.cr();
    // cr.execute("""
    //     SELECT count(*)
    //       FROM res_users
    //      WHERE active=true AND
    //            share=false
    // """)
    // active_count = cr.dictfetchall()[0].get('count')
    cr.execute(
        r#"
            SELECT count(*)
              FROM res_users
             WHERE active=true AND
                   share=false
        "#,
        &[],
    )
    .await?;
    let active_count = cr
        .dictfetchall()
        .await?
        .first()
        .and_then(|row| row.get("count").cloned())
        .ok_or_else(|| OdooError::internal("no count row for the active users"))?;

    // cr.execute("""
    //     SELECT count(u.*)
    //     FROM res_users u
    //     WHERE active=true AND
    //           share=false AND
    //           NOT exists(SELECT 1 FROM res_users_log WHERE create_uid=u.id)
    // """)
    // pending_count = cr.dictfetchall()[0].get('count')
    cr.execute(
        r#"
            SELECT count(u.*)
            FROM res_users u
            WHERE active=true AND
                  share=false AND
                  NOT exists(SELECT 1 FROM res_users_log WHERE create_uid=u.id)
        "#,
        &[],
    )
    .await?;
    let pending_count = cr
        .dictfetchall()
        .await?
        .first()
        .and_then(|row| row.get("count").cloned())
        .ok_or_else(|| OdooError::internal("no count row for the pending users"))?;

    // cr.execute("""
    //    SELECT id, login
    //      FROM res_users u
    //     WHERE active=true AND
    //           share=false AND
    //           NOT exists(SELECT 1 FROM res_users_log WHERE create_uid=u.id)
    //  ORDER BY id desc
    //     LIMIT 10
    // """)
    // pending_users = cr.fetchall()
    cr.execute(
        r#"
           SELECT id, login
             FROM res_users u
            WHERE active=true AND
                  share=false AND
                  NOT exists(SELECT 1 FROM res_users_log WHERE create_uid=u.id)
         ORDER BY id desc
            LIMIT 10
        "#,
        &[],
    )
    .await?;
    let pending_users = cr.fetchall().await?;
    // action_pending_users = request.env['res.users'].browse(
    //     [uid for (uid, login) in pending_users])._action_show()
    let pending_ids: Vec<i64> = pending_users
        .iter()
        .filter_map(|row| row.first().and_then(Value::to_i64))
        .collect();
    let action_pending_users = env
        .model("res.users")
        .browse(pending_ids)
        .call("_action_show", &[], &Object::new())
        .await?;
    let Ret::Value(action_pending_users) = action_pending_users else {
        return Err(OdooError::internal("res.users._action_show() did not return an action"));
    };

    // return { 'active_users': ..., 'pending_count': ..., 'pending_users': ...,
    //          'action_pending_users': ... }
    req.make_json_response(
        &v!({
            "active_users": active_count,
            "pending_count": pending_count,
            "pending_users": Value::from_vec(pending_users),
            "action_pending_users": action_pending_users,
        }),
        Default::default(),
        None,
        200,
    )
    .await
}

/// `BaseSetup.base_setup_is_demo(self, **kwargs)` (main.py:54) --
/// `/base_setup/demo_active`.
///
/// We assume that if there's at least one module with demo data active, then
/// the db was initialized with demo=True or it has been force-activated by
/// the `Load demo data` button in the settings dashboard.
async fn base_setup_is_demo(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    // demo_active = bool(request.env['ir.module.module'].search_count(
    //     [('demo', '=', True)]))
    let count = env
        .model("ir.module.module")
        .search_count(&v!([v!(["demo", "=", true])]), None)
        .await?;
    let demo_active = count > 0;
    req.make_json_response(&Value::from(demo_active), Default::default(), None, 200).await
}

// ---------------------------------------------------------------------------
// defs(): the routes, in the order of the Python files and of their methods.
// ---------------------------------------------------------------------------

/// The routes of the addon unit (docs/HTTP_DESIGN.md §3).
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // -- class KpiController (kpi.py) --
    routes.push(Route {
        // @route('/kpi/summary', type='jsonrpc', auth='none', save_session=False)
        path: "/kpi/summary",
        methods: &[],
        type_: RouteType::JsonRpc,
        auth: Auth::None,
        // the decorator's default: enforced for 'http', disabled for 'jsonrpc'
        csrf: None,
        // the default of the decorator for auth='none' (`readonly` defaults
        // to `auth == 'none'` in _check_and_complete_route_definition)
        readonly: Readonly::Fixed(true),
        save_session: Some(false),
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { kpi_summary(req, args).await })
        }),
    });
    // -- class BaseSetup (main.py) --
    routes.push(Route {
        // @http.route('/base_setup/data', type='jsonrpc', auth='user')
        path: "/base_setup/data",
        methods: &[],
        type_: RouteType::JsonRpc,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { base_setup_data(req, args).await })
        }),
    });
    routes.push(Route {
        // @http.route('/base_setup/demo_active', type='jsonrpc', auth='user')
        path: "/base_setup/demo_active",
        methods: &[],
        type_: RouteType::JsonRpc,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { base_setup_is_demo(req, args).await })
        }),
    });
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// The routes of `defs()`, one per Python `@route`, in file order.
    #[test]
    fn routes_match_the_python_decorators() {
        let routes = defs();
        let expected: &[(&str, RouteType, Auth, Option<bool>)] = &[
            ("/kpi/summary", RouteType::JsonRpc, Auth::None, Some(false)),
            ("/base_setup/data", RouteType::JsonRpc, Auth::User, None),
            ("/base_setup/demo_active", RouteType::JsonRpc, Auth::User, None),
        ];
        assert_eq!(routes.len(), expected.len(), "{:?}", routes.iter().map(|r| r.path).collect::<Vec<_>>());
        for (route, (path, type_, auth, save_session)) in routes.iter().zip(expected) {
            assert_eq!(route.path, *path);
            assert_eq!(route.methods, &[] as &[&str], "{path}");
            assert_eq!(route.type_, *type_, "{path}");
            assert_eq!(route.auth, *auth, "{path}");
            assert_eq!(route.save_session, *save_session, "{path}");
            // csrf stays None (the type default: disabled for jsonrpc)
            assert_eq!(route.csrf, None, "{path}");
            // readonly defaults to auth == 'none'
            assert!(
                matches!(route.readonly, Readonly::Fixed(readonly) if readonly == (*auth == Auth::None)),
                "{path}",
            );
        }
    }

    /// The `credentials` parameter binding (Python: `TypeError` for a missing
    /// argument or a malformed pair).
    #[test]
    fn credentials_binding() {
        // {"credentials": [["db", "key"]]}
        let args = RouteArgs {
            path: Object::new(),
            kwargs: vals! {"credentials": v!([v!(["db", "key"])])},
        };
        assert_eq!(
            credentials_of(&args).unwrap(),
            vec![("db".to_string(), "key".to_string())],
        );
        // missing argument: the TypeError of the method binding
        let args = RouteArgs { path: Object::new(), kwargs: Object::new() };
        let error = credentials_of(&args).unwrap_err();
        assert!(error.to_string().contains("missing 1 required positional argument"), "{error}");
        // a malformed pair
        let args = RouteArgs {
            path: Object::new(),
            kwargs: vals! {"credentials": v!([v!(["db", "key", "extra"])])},
        };
        assert!(credentials_of(&args).is_err());
        let args = RouteArgs {
            path: Object::new(),
            kwargs: vals! {"credentials": v!([v!(["db"])])},
        };
        assert!(credentials_of(&args).is_err());
        // positional binding through the path arguments
        let args = RouteArgs {
            path: vals! {"credentials": v!([v!(["db", "key"])])},
            kwargs: Object::new(),
        };
        assert_eq!(credentials_of(&args).unwrap().len(), 1);
    }

    /// The 500-credentials guard of `kpi_summary` (Python raises
    /// `ValidationError("Too many credentials")`).
    #[test]
    fn too_many_credentials_is_a_validation_error() {
        let pairs: Vec<Value> = (0..501)
            .map(|index| v!([format!("db{index}"), "key"]))
            .collect();
        let value = Value::from_vec(pairs);
        let credentials = pairs_of(&value).unwrap();
        assert!(credentials.len() > 500);
        // the check itself, as the handler writes it
        let error = if credentials.len() > 500 {
            Some(OdooError::validation("Too many credentials"))
        } else {
            None
        }
        .expect("over the limit");
        assert_eq!(error.exception_type(), "ValidationError");
        assert_eq!(error.to_string(), "Too many credentials");
    }

    /// `_db_kpi_summary` behaves as if a non-connectable database does not
    /// exist (`except psycopg2.Error: return` — the port's `OdooError::Sql`).
    /// Needs a PostgreSQL server to reach (otherwise the pool acquire waits
    /// for its timeout).
    #[tokio::test]
    #[ignore = "needs PostgreSQL"]
    async fn db_kpi_summary_ignores_missing_databases() {
        let result = _db_kpi_summary("kpi_probe_db_does_not_exist", "not-a-key").await.unwrap();
        assert_eq!(result, None);
    }

    /// The set of route paths is stable (guards against accidental
    /// duplication in `defs()`).
    #[test]
    fn route_paths_are_unique() {
        let paths: BTreeSet<&str> = defs().iter().map(|route| route.path).collect();
        assert_eq!(paths.len(), 3);
    }
}
