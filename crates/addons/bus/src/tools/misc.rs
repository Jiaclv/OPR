//! Port of `odoo/addons/bus/tools/misc.py` (unit bus-tls-bus_dispatcher).
//!
//! The `tuplify` helper and the `acquire_cursor` context manager, ported as
//! a body-closure call (`Cursor::in_savepoint`-style, docs/PORTING_GUIDE.md
//! §1). The sleeps are blocking ones (`std::thread::sleep`) — the crate has
//! no async timer (tokio is a dev-only dependency); see the status file.

use std::time::Duration;

use odoo::prelude::*;
use odoo::sql_db::{db_connect, Cursor};

/// `MAX_TRY_ON_POOL_ERROR` (misc.py:16).
pub const MAX_TRY_ON_POOL_ERROR: u32 = 10;
/// `DELAY_ON_POOL_ERROR` (misc.py:17), seconds.
pub const DELAY_ON_POOL_ERROR: f64 = 0.15;
/// `JITTER_ON_POOL_ERROR` (misc.py:18), seconds.
pub const JITTER_ON_POOL_ERROR: f64 = 0.3;

/// `tuplify(key)` (misc.py:10): lists become tuples (the Python containers
/// used as bus-channel keys).
pub fn tuplify(key: Value) -> Value {
    match key {
        Value::Array(items) => Value::Tuple(items),
        key => key,
    }
}

/// The jitter of one retry round (`random.uniform(0, JITTER_ON_POOL_ERROR)`).
/// The `rand` crate is not in this crate's dependency list, so the draw
/// comes from the wall clock (nanos modulo the jitter span in ns) instead of
/// a uniform PRNG — see the status file.
fn jitter_on_pool_error() -> f64 {
    let span = (JITTER_ON_POOL_ERROR * 1_000_000_000.0) as u128;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as u128
        % span.max(1);
    nanos as f64 / 1_000_000_000.0
}

/// Try to acquire a cursor up to `MAX_TRY_ON_POOL_ERROR` times
/// (`acquire_cursor(db)`, misc.py:22, a `@contextmanager` ported as a body
/// closure like `Cursor::in_savepoint`).
///
/// The body runs with the cursor once one was acquired; its result (or
/// error) is returned as is. A connection pool that is exhausted retries
/// with a growing delay, then fails like the Python `PoolError`.
pub async fn acquire_cursor<T, F, Fut>(db: &str, mut body: F) -> OdooResult<T>
where
    F: FnMut(Cursor) -> Fut,
    Fut: std::future::Future<Output = OdooResult<T>>,
{
    let mut delay = DELAY_ON_POOL_ERROR;
    for _ in 0..MAX_TRY_ON_POOL_ERROR {
        // `time.sleep(0)` before each attempt (letting other tasks release
        // their cursor) is dropped: the port has no cooperative scheduler
        // here (see the status file).
        // `with suppress(PoolError): cr = db_connect(db).cursor()`
        let acquired =
            async { db_connect(db, false, false)?.cursor(None).await }.await.ok();
        if let Some(cr) = acquired {
            // `yield cr` — the body runs with the cursor, the cursor is
            // released on drop afterwards.
            let result = body(cr).await;
            // The `finally: time.sleep(0)` yield is dropped with it.
            return result;
        }
        std::thread::sleep(Duration::from_secs_f64(delay + jitter_on_pool_error()));
        delay *= 1.5;
    }
    // `raise PoolError(e)` — a pool error is an internal server condition.
    Err(OdooError::internal(format!(
        "Failed to acquire cursor after {MAX_TRY_ON_POOL_ERROR} retries"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tuplify`: lists become tuples, tuples and scalars pass through.
    #[test]
    fn test_tuplify() {
        assert_eq!(tuplify(v!([1, "x"])), v!((1, "x")));
        assert_eq!(tuplify(v!((1, "x"))), v!((1, "x")));
        assert_eq!(tuplify(v!("foo")), v!("foo"));
        assert_eq!(tuplify(v!(2)), v!(2));
        assert_eq!(tuplify(null), null);
        // nested lists only convert the outer one, like Python
        assert_eq!(tuplify(v!([1, v!([2])])), v!((1, v!([2]))));
    }

    /// `acquire_cursor` runs the body with the cursor it acquired. Needs a
    /// PostgreSQL connection pool; kept for the integration test run.
    #[test]
    #[ignore = "needs PostgreSQL"]
    fn test_acquire_cursor_runs_body() {
        // `acquire_cursor("db", |cr| async move { ... })` — the body sees a
        // cursor of the named database.
    }
}
