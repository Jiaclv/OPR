//! Port of `odoo/http/retrying.py` (unit: http-dispatch).
//!
//! `retrying` calls a function in a loop until the SQL transaction commits
//! with no serialization error, rolling the transaction back in between. The
//! Python function catches the exceptions (`IntegrityError`,
//! `OperationalError`, `ConcurrencyError`) of a `func()` call; the port
//! matches on the `OdooError` of the boxed future, mapping the psycopg2
//! exception classes onto the SQLSTATE classes they stand for (see
//! [`is_integrity_error`] / [`is_operational_error`]).

use std::future::Future;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use rand::Rng;

/// The Python `_logger = logging.getLogger('odoo.http')`.
fn logger() -> odoo::netsvc::Logger {
    odoo::netsvc::Logger::new("odoo.http")
}

/// How many times retrying() is allowed to retry (`MAX_TRIES_ON_CONCURRENCY_FAILURE`).
pub const MAX_TRIES_ON_CONCURRENCY_FAILURE: u32 = 5;

/// `psycopg2.IntegrityError`: the SQLSTATE class 23
/// (integrity_constraint_violation) — `UniqueViolation`, `ForeignKeyViolation`,
/// `NotNullViolation`, `CheckViolation`, `ExclusionViolation`.
fn is_integrity_error(error: &SqlError) -> bool {
    error.code.starts_with("23")
}

/// `psycopg2.OperationalError`: the SQLSTATE classes 08 (connection exceptions,
/// [`SqlError::is_connection_error`]) and 53/54/55/57 (insufficient resources,
/// program limit exceeded — `LockNotAvailable` —, operator intervention,
/// admin shutdown, query canceled).
fn is_operational_error(error: &SqlError) -> bool {
    error.is_connection_error() || error.code.starts_with('5')
}

/// Call ``func`` in a loop until the SQL transaction commits with no
/// serialisation error. It rollbacks the transaction in between calls.
///
/// A serialisation error occurs when two independent transactions
/// attempt to commit incompatible changes such as writing different
/// values on a same record. The first transaction to commit works, the
/// second is canceled with a :class:`psycopg2.errors.SerializationFailure`.
///
/// This function intercepts those serialization errors, rollbacks the
/// transaction, reset things that might have been modified, waits a
/// random bit, and then calls the function again.
///
/// It calls the function up to ``MAX_TRIES_ON_CONCURRENCY_FAILURE`` (5)
/// times. The time it waits between calls is random with an exponential
/// backoff: ``random.uniform(0.0, 2 ** i)`` where ``i`` is the n° of
/// the current attempt and starts at 1.
///
/// :param func: The function to call, you can pass arguments
///     using :func:`functools.partial`.
/// :param env: The environment where the registry
///     and the cursor are taken.
/// :param close_on_commit: Close the cursor after committing
pub async fn retrying<T, F, Fut>(mut func: F, env: &Environment, close_on_commit: bool) -> OdooResult<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = OdooResult<T>>,
{
    let mut tryno: u32 = 0;
    let result;
    loop {
        tryno += 1;
        match func().await {
            Ok(value) => {
                // Python: `if not env.cr.closed: env.cr.flush()  # submit the changes to the database`
                if !env.cr().is_closed() {
                    env.cr().flush().await?;
                }
                result = value;
                break;
            }
            Err(exc) => {
                // Python: `except (psycopg2.IntegrityError, psycopg2.OperationalError,
                //     ConcurrencyError) as exc:` — the errors outside the classes
                // are not caught and propagate.
                let caught = match &exc {
                    OdooError::ConcurrencyError(_) => true,
                    OdooError::Sql(sql) => is_integrity_error(sql) || is_operational_error(sql),
                    _ => false,
                };
                if !caught {
                    return Err(exc);
                }
                // Python: `if env.cr.closed: raise`
                if env.cr().is_closed() {
                    return Err(exc);
                }
                // Python: `env.cr.rollback()`
                env.cr().rollback().await?;

                // Python: `if request:` — reset the `session` attribute of the
                // request, which may have been modified during the transaction
                // (`from .router import _set_session_and_dbname`). The port has
                // the task-local request (docs/HTTP_DESIGN.md §2); the router
                // function is unit http-routing.
                if crate::root::request_opt().is_some() {
                    // Python also rewinds the seekable files of
                    // `request.httprequest.files` — the port's uploaded files
                    // are `{filename, content_type, data}` objects whose bytes
                    // are already in memory, there is nothing to rewind (see
                    // the status file).
                    todo!(
                        "TODO(port): retrying.py:73 uses router._set_session_and_dbname (unit http-routing)"
                    )
                }

                if let OdooError::Sql(sql_error) = &exc {
                    if is_integrity_error(sql_error) {
                        // Python:
                        //   model = env['base']
                        //   for rclass in env.registry.values():
                        //       if exc.diag.table_name == rclass._table:
                        //           model = env[rclass._name]
                        //           break
                        //   message = env._(
                        //       "The operation cannot be completed: %s",
                        //       model._sql_error_to_message(exc))
                        //   raise ValidationError(message) from exc
                        todo!(
                            "TODO(port): retrying.py:88 uses env._ and model._sql_error_to_message (unit orm-schema / tools-*)"
                        )
                    }
                    if !sql_error.is_concurrency_error() {
                        // Python: `if isinstance(exc, PG_CONCURRENCY_EXCEPTIONS_TO_RETRY):
                        //     error = psycopg2.errorcodes.lookup(exc.pgcode) ... else: raise`
                        return Err(exc);
                    }
                    // Python: `error = psycopg2.errorcodes.lookup(exc.pgcode)`
                    let error = sql_error.kind.name();
                    retry_or_raise(&exc, error, tryno).await?;
                    continue;
                }
                // Python: `elif isinstance(exc, ConcurrencyError): error = repr(exc)`
                let OdooError::ConcurrencyError(message) = &exc else {
                    // unreachable: the `caught` check above only let SQL errors
                    // and ConcurrencyError through
                    unreachable!("retrying catches only SQL and ConcurrencyError errors")
                };
                let error = format!("ConcurrencyError({message:?})");
                retry_or_raise(&exc, &error, tryno).await?;
            }
        }
    }

    // Python: `if not env.cr.closed: env.cr._closing = close_on_commit  # cursor
    //     should not be used after the commit; env.cr.commit()` — the port's
    // `Cursor` has no public `_closing` flag (see the status file): the cursor
    // stays usable when `close_on_commit` is false instead of refusing the
    // later uses.
    if !env.cr().is_closed() {
        let _ = close_on_commit;
        env.cr().commit().await?; // effectively commits and execute post-commits
    }
    Ok(result)
}

/// The shared tail of a caught concurrency error
/// (`retrying.py:100-108`): give up after `MAX_TRIES_ON_CONCURRENCY_FAILURE`
/// tries, else wait a random exponential backoff and let the caller loop.
///
/// Returns `Err(exc)` when the maximum number of tries is reached (Python
/// re-raises); `Ok(())` when the caller should try again.
async fn retry_or_raise(exc: &OdooError, error: &str, tryno: u32) -> OdooResult<()> {
    let tryleft = MAX_TRIES_ON_CONCURRENCY_FAILURE - tryno;
    if tryleft == 0 {
        logger().info(format!("{error}, maximum number of tries reached!"));
        return Err(exc.clone());
    }

    let wait_time = rand::rng().random_range(0.0..=(2f64.powi(tryno as i32)));
    logger().info(format!("{error}, {tryleft} tries left, try again in {wait_time:.4} sec..."));
    tokio::time::sleep(std::time::Duration::from_secs_f64(wait_time)).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::sql_db::Cursor;
    use odoo_orm::registry::Registry;

    /// An environment on a detached cursor (no database): the cursor reports
    /// itself closed, like an unusable transaction.
    fn test_env() -> Environment {
        let mut registry = Registry::init("retrying_test_db", Vec::new());
        registry.models.insert(
            "base".into(),
            std::sync::Arc::new(odoo_orm::model_class::ModelClass::new(
                "base",
                odoo_orm::model_class::ModelMeta::new("base"),
            )),
        );
        let registry = std::sync::Arc::new(registry);
        let cr = Cursor::detached("retrying_test_db");
        Environment::new(cr, odoo_orm::utils::SUPERUSER_ID, Object::new(), false, registry).unwrap()
    }

    /// A successful call flushes and commits, and returns the value.
    #[tokio::test]
    async fn test_retrying_success() {
        let env = test_env();
        let result = retrying(|| async { Ok::<_, OdooError>(42) }, &env, true).await.unwrap();
        assert_eq!(result, 42);
    }

    /// An error outside the caught classes propagates immediately.
    #[tokio::test]
    async fn test_retrying_propagates_other_errors() {
        let env = test_env();
        let mut calls = 0;
        let result = retrying(
            || {
                calls += 1;
                async { Err::<i64, _>(OdooError::user("nope")) }
            },
            &env,
            true,
        )
        .await;
        assert!(matches!(result, Err(OdooError::UserError(_))));
        assert_eq!(calls, 1);
    }

    /// A concurrency error on a closed cursor propagates (`if env.cr.closed: raise`).
    #[tokio::test]
    async fn test_retrying_closed_cursor_raises() {
        let env = test_env(); // the detached cursor reports itself closed
        let mut calls = 0;
        let result = retrying(
            || {
                calls += 1;
                async { Err::<i64, _>(OdooError::concurrency("serialization failure")) }
            },
            &env,
            true,
        )
        .await;
        assert!(matches!(result, Err(OdooError::ConcurrencyError(_))));
        assert_eq!(calls, 1);
    }

    /// The SQLSTATE classes of the psycopg2 exceptions the Python file catches.
    #[test]
    fn test_sql_error_classes() {
        let integrity = |code: &str| SqlError {
            message: String::new(),
            code: code.into(),
            kind: odoo::SqlErrorKind::from_sqlstate(code),
            constraint_name: None,
            table_name: None,
            column_name: None,
            detail: None,
            hint: None,
        };
        // IntegrityError: class 23
        assert!(is_integrity_error(&integrity("23505")));
        assert!(is_integrity_error(&integrity("23503")));
        assert!(!is_integrity_error(&integrity("40001")));
        // OperationalError: classes 08 and 5x (incl. LockNotAvailable 55P03)
        assert!(is_operational_error(&integrity("08006")));
        assert!(is_operational_error(&integrity("55P03")));
        assert!(is_operational_error(&integrity("57P01")));
        assert!(is_operational_error(&integrity("57014")));
        assert!(!is_operational_error(&integrity("42601")));
        // the concurrency trio of PG_CONCURRENCY_EXCEPTIONS_TO_RETRY
        assert!(integrity("40001").is_concurrency_error()); // SerializationFailure
        assert!(integrity("40P01").is_concurrency_error()); // DeadlockDetected
        assert!(integrity("55P03").is_concurrency_error()); // LockNotAvailable
        assert!(!integrity("23505").is_concurrency_error());
    }
}
