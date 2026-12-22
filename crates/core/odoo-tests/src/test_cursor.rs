//! Port of `odoo/tests/test_cursor.py` (unit: tests-case).
//!
//! Python subclasses `Cursor` with `TestCursor`; the Rust `Cursor` is a final
//! handle type, so the port composes: a [`TestCursor`] owns a
//! [`MockedPsycoConnection`] that wraps the real cursor, and re-implements the
//! inherited `Cursor` methods (`flush`, `commit`, `rollback`, `close`) with
//! the mocked connection in place of the real one — this is inheritance with
//! one overridden dependency, spelled out (see the status file, Deviations).
//!
//! The Python class attributes that live on the cursor or on `common`'s
//! globals have port equivalents:
//! - `_cursors_stack` — the [`CURSORS_STACK`] static (identity is a per-cursor
//!   id, `id(self)` in Python);
//! - the `threading.RLock` — [`TestCursorLock`] (`std::sync::ReentrantLock`
//!   can neither be released manually nor acquired with a timeout);
//! - the queries of the savepoint go through the wrapped cursor
//!   (`execute_raw`), so they are counted by `sql_counter` — Python hides
//!   them behind the raw connection object; see the status file.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, RwLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use tokio::sync::Mutex as AsyncMutex;

use odoo::prelude::*;
use odoo::sql_db::{Callbacks, Cursor, CursorHooks, Savepoint};

/// `MockedPsycoConnection._when_closed`: the callback run when the cursor is
/// given back (the flushing exit `common.flushing_cursor` installs — unit
/// tests-common).
pub type WhenClosed = Box<dyn Fn() -> odoo::sql_db::BoxFuture<'static, OdooResult<()>> + Send>;

/// `TestCursor._cursors_stack`: the test cursors currently open, outermost
/// last. Python keys the list by object identity; the port keeps
/// [`Arc`]s (also what `common.check_cursor_stack` walks).
static CURSORS_STACK: LazyLock<Mutex<Vec<Arc<TestCursor>>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// The ids handed to the test cursors (`id(self)`).
static CURSOR_IDS: AtomicU64 = AtomicU64::new(1);

/// `threading.RLock`, the reentrant lock `common.py` hands to `TestCursor` to
/// serialize concurrent requests (`_registry_test_lock`). `std::sync::
/// ReentrantLock` cannot be acquired with a timeout nor released before the
/// end of a scope, so the port carries this small equivalent with exactly the
/// two operations the Python uses.
pub struct TestCursorLock {
    /// `(holder, count)`: the thread owning the lock and its reentrancy depth.
    state: Mutex<(Option<ThreadId>, u32)>,
    cond: Condvar,
}

impl TestCursorLock {
    /// `threading.RLock()`
    pub fn new() -> Arc<TestCursorLock> {
        Arc::new(TestCursorLock {
            state: Mutex::new((None, 0)),
            cond: Condvar::new(),
        })
    }

    /// `lock.acquire(timeout=lock_timeout)`: block up to `timeout`; the
    /// current holder re-enters immediately.
    pub fn acquire_timeout(&self, timeout: Duration) -> bool {
        let me = std::thread::current().id();
        let deadline = Instant::now() + timeout;
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            match &state.0 {
                None => {
                    state.0 = Some(me);
                    state.1 = 1;
                    return true;
                }
                Some(holder) if holder == &me => {
                    state.1 += 1;
                    return true;
                }
                _ => {}
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (next, wait) = self
                .cond
                .wait_timeout(state, left)
                .unwrap_or_else(|p| p.into_inner());
            state = next;
            if wait.timed_out() {
                // one last look: the lock may have been freed while we woke up
                return if state.0.is_none() {
                    state.0 = Some(me);
                    state.1 = 1;
                    true
                } else {
                    false
                };
            }
        }
    }

    /// `lock.release()`. (Python raises `RuntimeError` when the caller does
    /// not own the lock; the port logs and ignores, see the status file.)
    pub fn release(&self) {
        let me = std::thread::current().id();
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.0.as_ref() != Some(&me) || state.1 == 0 {
            log::error!("release unlocked TestCursorLock");
            return;
        }
        state.1 -= 1;
        if state.1 == 0 {
            state.0 = None;
            self.cond.notify_all();
        }
    }

    /// `RegistryRLock.count` (the reentrancy depth, read by
    /// `common.release_test_lock`).
    pub fn count(&self) -> u32 {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).1
    }
}

impl Default for TestCursorLock {
    fn default() -> TestCursorLock {
        TestCursorLock {
            state: Mutex::new((None, 0)),
            cond: Condvar::new(),
        }
    }
}

/// The stand-in for `psycopg2`'s connection of a test cursor: the mocked
/// connection wrapping the real cursor. In order to simulate commit and
/// rollback, the connection maintains a savepoint at its last commit. This
/// savepoint is created lazily.
pub struct MockedPsycoConnection {
    /// `self._cursor`: the real cursor the queries run through.
    pub cursor: Cursor,
    /// `self.readonly`
    pub readonly: bool,
    /// `self._savepoint`
    pub savepoint: AsyncMutex<Option<Savepoint>>,
    /// `self._when_closed`
    pub when_closed: AsyncMutex<Option<WhenClosed>>,
}

impl MockedPsycoConnection {
    /// `MockedPsycoConnection(cursor, readonly)`
    pub fn new(cursor: Cursor, readonly: bool) -> MockedPsycoConnection {
        MockedPsycoConnection {
            cursor,
            readonly,
            savepoint: AsyncMutex::new(None),
            when_closed: AsyncMutex::new(None),
        }
    }

    /// `set_session(*a, **kw)`: ignoring.
    pub fn set_session(&self) {}

    /// `give_back(keep_in_pool=True)`: run `_when_closed` (the `del self._obj`
    /// of the Python releases the raw cursor; the Rust `Cursor` owns its
    /// pooled connection).
    pub async fn give_back(&self) {
        if let Some(when_closed) = self.when_closed.lock().await.take() {
            if let Err(err) = when_closed().await {
                log::error!("Error while closing the flushing cursor: {err}");
            }
        }
    }

    /// `_check_savepoint()`: create the savepoint lazily, on the wrapped
    /// cursor.
    pub async fn _check_savepoint(&self) -> OdooResult<()> {
        let mut savepoint = self.savepoint.lock().await;
        if savepoint.is_some() {
            return Ok(());
        }
        // We use the wrapped cursor for the savepoint; the Python uses the raw
        // connection object so the savepoint queries stay out of the query
        // counts. Those queries are tests artefacts and should be invisible —
        // in the port they are counted by `sql_counter` (see the status file).
        let created = self.cursor.savepoint(false).await?;
        *savepoint = Some(created);
        if self.readonly {
            // this will simulate a readonly connection
            self.cursor.execute_raw("SET TRANSACTION READ ONLY").await?;
        }
        Ok(())
    }

    /// `commit()`
    pub async fn commit(&self) -> OdooResult<()> {
        let mut savepoint = self.savepoint.lock().await;
        if let Some(savepoint) = savepoint.as_mut() {
            // readonly transaction must rollback the read only flag
            // in any case, no changes have been made
            savepoint.close(self.readonly).await?;
        }
        *savepoint = None;
        Ok(())
    }

    /// `rollback()`
    pub async fn rollback(&self) -> OdooResult<()> {
        let mut savepoint = self.savepoint.lock().await;
        if let Some(savepoint) = savepoint.as_mut() {
            savepoint.close(true).await?;
        }
        *savepoint = None;
        Ok(())
    }

    /// `reset()`
    pub async fn reset(&self) -> OdooResult<()> {
        self.rollback().await
    }

    /// The `closed` property: `self._cursor.closed`.
    pub fn is_closed(&self) -> bool {
        self.cursor.is_closed()
    }

    // `__getattr__` (delegate everything to `self._cursor._cnx`) has no Rust
    // counterpart: the callers use `self.cursor` directly.
}

/// A pseudo-cursor to be used for tests, on top of a real cursor. It keeps
/// the transaction open across requests, and simulates committing, rolling
/// back, and closing:
///
/// ```text
/// +------------------------+---------------------------------------------------+
/// |  test cursor           | queries on actual cursor                          |
/// +========================+===================================================+
/// |``cr = TestCursor(...)``|                                                   |
/// +------------------------+---------------------------------------------------+
/// | ``cr.execute(query)``  | SAVEPOINT test_cursor_N (if not savepoint)        |
/// |                        | query                                             |
/// +------------------------+---------------------------------------------------+
/// |  ``cr.commit()``       | RELEASE SAVEPOINT test_cursor_N (if savepoint)    |
/// +------------------------+---------------------------------------------------+
/// |  ``cr.rollback()``     | ROLLBACK TO SAVEPOINT test_cursor_N (if savepoint)|
/// +------------------------+---------------------------------------------------+
/// |  ``cr.close()``        | ROLLBACK TO SAVEPOINT test_cursor_N (if savepoint)|
/// |                        | RELEASE SAVEPOINT test_cursor_N (if savepoint)    |
/// +------------------------+---------------------------------------------------+
/// ```
pub struct TestCursor {
    /// `self._cnx`: the mocked connection (holding the real cursor).
    pub cnx: MockedPsycoConnection,
    /// `self._closed`: consider closed until acquired, then open, then closed
    /// again by `_close`.
    closed: AtomicBool,
    /// `self._closing`
    closing: AtomicBool,
    /// `self._now`
    now: Mutex<Option<NaiveDateTime>>,
    /// `self._lock`: we use a lock to serialize concurrent requests.
    lock: Arc<TestCursorLock>,
    /// `id(self)`, the identity `_cursors_stack` compares.
    id: u64,
    /// `self.precommit` / `self.postcommit` / `self.prerollback` /
    /// `self.postrollback` — every cursor instance owns its callbacks.
    pub precommit: Arc<Callbacks>,
    pub postcommit: Arc<Callbacks>,
    pub prerollback: Arc<Callbacks>,
    pub postrollback: Arc<Callbacks>,
    /// `self.cache`: a request-scoped cache, cleared when the cursor closes.
    pub cache: Arc<Mutex<HashMap<String, Value>>>,
    /// `self.transaction`: the ORM transaction hooks attached to this cursor.
    transaction: Arc<RwLock<Option<Arc<dyn CursorHooks>>>>,
}

impl TestCursor {
    /// `TestCursor(cursor, lock, readonly)`: wrap the real `cursor`
    /// (test_cursor.py:42-76).
    ///
    /// The `current_test` reads of the Python
    /// (`odoo.modules.module.current_test`) are the crate-local
    /// [`crate::common::helpers::current_test`] snapshot: the constructor
    /// asserts a test is running (`'Test Cursor without active test ?'`),
    /// runs its `assertCanOpenTestCursor` (the cookie check — the receiver
    /// IS the current test, so the identity branch never triggers), and
    /// takes `current_test.test_cursor_lock_timeout` as the lock timeout.
    /// The flushing-cursor setup of the tail (test_cursor.py:68-71:
    /// `flushing_cursor(cursor)` entered here, its exit stored in
    /// `cnx.when_closed`) runs its disabled and no-transaction branches; the
    /// simulate-commit branch is the remaining seam (see the status file).
    pub async fn new(cursor: &Cursor, lock: Arc<TestCursorLock>, readonly: bool) -> OdooResult<Arc<TestCursor>> {
        // `current_test = odoo.modules.module.current_test;
        //  assert current_test, 'Test Cursor without active test ?'`
        let current = crate::common::helpers::current_test()
            .ok_or_else(|| OdooError::internal("Test Cursor without active test ?"))?;
        // `current_test.assertCanOpenTestCursor()`
        crate::common::helpers::assert_can_open_test_cursor(&current).await?;
        // `lock_timeout = current_test.test_cursor_lock_timeout`
        let lock_timeout = crate::common::base_case::test_cursor_lock_timeout();
        let test_cursor =
            Self::new_unchecked(cursor, lock.clone(), readonly, lock_timeout, Some(&current)).await?;

        // `flushing = flushing_cursor(cursor); flushing.__enter__();
        //  self._cnx._when_closed = lambda: flushing.__exit__(None, None, None)`
        // (test_cursor.py:68-71) — the branches of `flushing_cursor`:
        let transaction = odoo_orm::environments::Transaction::current(cursor);
        let when_closed: Option<WhenClosed> = if crate::common::helpers::disable_flushing_cursor() {
            // `_disable_flushing_cursor`: the generator yields and returns —
            // its exit is a no-op
            None
        } else if transaction.is_none() {
            // `if cr.transaction is None: cr.flush(); yield; return` — the
            // exit is a no-op too
            cursor.flush().await?;
            None
        } else {
            // the simulate-commit branch of `flushing_cursor`
            // (common.py:190-235) — the state-stack replacement, the
            // `cr._closing` flag and the ormcache parent layers are private
            // to odoo_orm::environments (see the status file).
            todo!(
                "TODO(port): test_cursor.py:69 enters common.flushing_cursor(cursor) — its \
                 simulate-commit region needs the odoo-orm transaction internals \
                 (odoo_orm::test_support, see the status file)"
            );
        };
        *test_cursor.cnx.when_closed.lock().await = when_closed;
        Ok(test_cursor)
    }

    /// The portable machinery of `__init__` (test_cursor.py:43-67: the
    /// construction, the lock acquisition, the second
    /// `assertCanOpenTestCursor`, the stack check, and the open/stack-push
    /// tail). `lock_timeout` is `current_test.test_cursor_lock_timeout`;
    /// `current` is the `current_test` snapshot for the second
    /// `assertCanOpenTestCursor` the Python runs after acquiring the lock
    /// (`None` for the unit tests, which run without a current test).
    pub async fn new_unchecked(
        cursor: &Cursor,
        lock: Arc<TestCursorLock>,
        readonly: bool,
        lock_timeout: Duration,
        current: Option<&crate::common::helpers::CurrentTest>,
    ) -> OdooResult<Arc<TestCursor>> {
        // `assert isinstance(cursor, Cursor) and not isinstance(cursor, TestCursor)`:
        // enforced by the types — the parameter is a bare `Cursor` handle.
        let test_cursor = Arc::new(TestCursor {
            cnx: MockedPsycoConnection::new(cursor.clone(), readonly),
            closed: AtomicBool::new(true), // consider closed until acquired
            closing: AtomicBool::new(false),
            now: Mutex::new(None),
            lock: lock.clone(),
            id: CURSOR_IDS.fetch_add(1, Ordering::SeqCst),
            precommit: Arc::new(Callbacks::new()),
            postcommit: Arc::new(Callbacks::new()),
            prerollback: Arc::new(Callbacks::new()),
            postrollback: Arc::new(Callbacks::new()),
            cache: Arc::new(Mutex::new(HashMap::new())),
            transaction: Arc::new(RwLock::new(None)),
        });
        if !lock.acquire_timeout(lock_timeout) {
            return Err(OdooError::internal(format!(
                "Unable to acquire lock for test cursor after {lock_timeout:?}"
            )));
        }
        // Check after acquiring in case current_test has changed.
        // This can happen if the request was hanging between two tests.
        // (`current_test.assertCanOpenTestCursor()`, test_cursor.py:58; on
        // error the lock is released, like the Python's except clause.)
        if let Some(current) = current {
            if let Err(error) = crate::common::helpers::assert_can_open_test_cursor(current).await {
                lock.release();
                return Err(error);
            }
        }
        let last = CURSORS_STACK
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .last()
            .cloned();
        if let Some(last_cursor) = last {
            if last_cursor.readonly() && !test_cursor.cnx.readonly && last_cursor.has_savepoint().await {
                lock.release();
                return Err(OdooError::internal("Opening a read/write test cursor from a readonly one"));
            }
        }
        test_cursor.closed.store(false, Ordering::SeqCst);
        CURSORS_STACK
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(test_cursor.clone());
        Ok(test_cursor)
    }

    /// The `closed` property: `self._closed or bool(self._cnx.closed)`.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst) || self.cnx.is_closed()
    }

    /// `self._closed` (what `common.check_cursor_stack` inspects).
    pub fn is_self_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// The `_closed = True` write of `common.check_cursor_stack` (common.py:1376):
    /// mark a test cursor that failed to close as closed so its lock is not
    /// held forever.
    pub fn mark_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// The `readonly` property: `bool(self._cnx.readonly)`.
    pub fn readonly(&self) -> bool {
        self.cnx.readonly
    }

    /// `self.id`, the `_cursors_stack` identity.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Whether the mocked connection holds a savepoint.
    async fn has_savepoint(&self) -> bool {
        self.cnx.savepoint.lock().await.is_some()
    }

    /// `self.dbname`
    pub fn dbname(&self) -> &str {
        self.cnx.cursor.dbname()
    }

    /// the `self._now = None` of the Python after a commit/rollback.
    fn reset_now(&self) {
        *self.now.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// `cr.transaction = transaction`
    pub fn set_transaction(&self, transaction: Option<Arc<dyn CursorHooks>>) {
        *self
            .transaction
            .write()
            .unwrap_or_else(|p| p.into_inner()) = transaction;
    }

    /// `cr.transaction`
    pub fn transaction(&self) -> Option<Arc<dyn CursorHooks>> {
        self.transaction.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    /// `cr.execute(query, params)`: check the state, then create the
    /// savepoint lazily and run the query on the shared connection.
    pub async fn execute(&self, query: impl AsRef<str>, params: &[Value]) -> OdooResult<()> {
        if self.is_closed() {
            // psycopg2.InterfaceError("Cursor already closed")
            return Err(OdooError::internal("Cursor already closed"));
        }
        // `if self._now is None: self._now = datetime.now()`
        let _ = self.now();
        self.cnx._check_savepoint().await?;
        self.cnx.cursor.execute(query, params).await
    }

    /// `cr.flush()`: flush the ORM and run the pre-commit hooks (the
    /// inherited `Cursor.flush`).
    pub async fn flush(&self) -> OdooResult<()> {
        // A hook may schedule another one or change ORM state: repeat, with a cap.
        for _ in 0..10 {
            if let Some(transaction) = self.transaction() {
                transaction.flush().await;
            }
            if self.precommit.is_empty() {
                return Ok(());
            }
            self.precommit.run().await?;
        }
        log::warn!("Too many iterations for flushing the cursor!");
        Ok(())
    }

    /// `cr.commit()`: the inherited `Cursor.commit`, with the mocked
    /// connection in place of the real one — releasing (or, when readonly,
    /// rolling back) the savepoint instead of committing.
    pub async fn commit(&self) -> OdooResult<()> {
        self.flush().await?;
        self.cnx.commit().await?;
        self.reset_now();
        self.prerollback.clear();
        self.postrollback.clear();
        if self.is_closing() {
            self._close().await?;
        }
        if self.postcommit.is_empty() {
            return Ok(());
        }
        self.postcommit.run().await?;
        if !self.is_closed() {
            self.rollback().await?;
        }
        Ok(())
    }

    /// `cr.rollback()`: the inherited `Cursor.rollback` (a mocked rollback —
    /// `ROLLBACK TO SAVEPOINT`, the transaction of the wrapped cursor stays),
    /// followed by the override of test_cursor.py:96-101.
    pub async fn rollback(&self) -> OdooResult<()> {
        self.rollback_base().await?;
        // rollback again to release the savepoint that may be created during
        // reset of the registry (after the rollback) which may perform queries
        if !self.is_closed() {
            self.cnx.rollback().await?;
        }
        Ok(())
    }

    /// The inherited `Cursor.rollback` body (sql_db.py:571-601; the same loop
    /// as `Cursor::rollback` in `odoo::sql_db`, with the mocked connection in
    /// place of the real one).
    async fn rollback_base(&self) -> OdooResult<()> {
        for _ in 0..10 {
            self.precommit.clear();
            self.postcommit.clear();
            if let Err(err) = self.prerollback.run().await {
                log::error!("Error during prerollback execution, ignore: {err}");
            }
            self.prerollback.clear();
            self.cnx.rollback().await?;
            self.reset_now();
            if self.is_closing() {
                self._close().await?;
                return Ok(());
            }
            if self.postrollback.is_empty() {
                return Ok(());
            }
            if let Err(err) = self.postrollback.run().await {
                if self.is_closed() {
                    log::error!("Error during postrollback execution, cursor closed: {err}");
                    return Ok(());
                }
                log::error!("Error during postrollback execution, rollback again: {err}");
                // make sure there are no more hooks and retry
                self.prerollback.clear();
                self.postrollback.clear();
            }
        }
        Ok(())
    }

    /// `cr.close()`: roll back what is left and release the lock
    /// (the inherited `Cursor.close`).
    pub async fn close(&self) -> OdooResult<()> {
        self.closing.store(true, Ordering::SeqCst);
        if self.is_self_closed() {
            return Ok(());
        }
        // The Python masks psycopg2.InterfaceError when the connection is
        // already closed; the port's rollback tolerates a closed cursor.
        let result = self.rollback().await;
        if !self.is_self_closed() {
            self._close().await?;
        }
        result
    }

    /// `TestCursor._close()`: the inherited `Cursor._close` (give the
    /// connection back, clear the cache) with the stack bookkeeping and the
    /// lock release of the override.
    async fn _close(&self) -> OdooResult<()> {
        // super()._close(): mark closed and give the connection back (this
        // runs `_when_closed`, the flushing exit).
        self.closed.store(true, Ordering::SeqCst);
        self.cnx.give_back().await;
        self.cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        // finally: pop the stack (propagating the sql_log_count to the main
        // cursor is inherent to the port's global counter) and release the lock
        let tos = CURSORS_STACK
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pop()
            .map(|cursor| cursor.id);
        if tos != Some(self.id) {
            log::warn!(
                "Found different un-closed cursor when trying to close {}: {:?}",
                self.id,
                tos,
            );
        }
        self.lock.release();
        Ok(())
    }

    /// `now()`: return the transaction's timestamp `datetime.now()`. The test
    /// cursor caches it locally (a query would run on the shared connection
    /// and be counted).
    pub fn now(&self) -> NaiveDateTime {
        {
            let mut now = self.now.lock().unwrap_or_else(|p| p.into_inner());
            if now.is_none() {
                *now = Some(chrono::Local::now().naive_local());
            }
        }
        self.now
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .expect("just set")
    }

    /// The `_cursors_stack` snapshot, for `common.check_cursor_stack`
    /// (common.py:1373) and the tests.
    pub fn cursors_stack() -> Vec<Arc<TestCursor>> {
        CURSORS_STACK
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The `test_cursor.TestCursor._cursors_stack = []` of
    /// `common.check_cursor_stack` (common.py:1377).
    pub fn clear_cursors_stack() {
        CURSORS_STACK
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// The global `_cursors_stack` is shared by every test of the process:
    /// the tests that open test cursors hold this lock, so they only see
    /// their own entries.
    static STACK_GUARD: Mutex<()> = Mutex::new(());

    /// The ids of the currently open test cursors.
    fn stack_ids() -> Vec<u64> {
        TestCursor::cursors_stack().iter().map(|cursor| cursor.id()).collect()
    }

    /// A cursor with no connection: every query fails with "Cursor already
    /// closed", like the Python with a closed connection — enough for the
    /// state machine.
    fn detached() -> Cursor {
        Cursor::detached("test_db")
    }

    fn lock() -> Arc<TestCursorLock> {
        TestCursorLock::new()
    }

    async fn open(cursor: &Cursor, readonly: bool) -> Arc<TestCursor> {
        // no current test in the unit tests: the `None` skips the second
        // `assertCanOpenTestCursor` of the Python
        TestCursor::new_unchecked(cursor, lock(), readonly, Duration::from_secs(1), None)
            .await
            .unwrap()
    }

    #[test]
    fn test_lock_reentrancy_and_timeout() {
        let lock = lock();
        assert!(lock.acquire_timeout(Duration::from_millis(10)));
        assert_eq!(lock.count(), 1);
        // re-entering from the same thread succeeds (threading.RLock)
        assert!(lock.acquire_timeout(Duration::from_millis(10)));
        assert_eq!(lock.count(), 2);
        lock.release();
        lock.release();
        assert_eq!(lock.count(), 0);

        // another thread cannot take it while held
        let lock2 = lock.clone();
        assert!(lock.acquire_timeout(Duration::from_millis(10)));
        let holder = std::thread::spawn(move || {
            assert!(!lock2.acquire_timeout(Duration::from_millis(50)));
        });
        holder.join().unwrap();
        lock.release();

        // once released, the other thread would take it
        assert_eq!(lock.count(), 0);
    }

    #[test]
    fn test_lock_release_without_acquire() {
        let lock = lock();
        // the Python raises RuntimeError; the port logs and ignores
        lock.release();
        assert_eq!(lock.count(), 0);
    }

    #[tokio::test]
    async fn test_open_and_close_stack() {
        let _guard = STACK_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        let cursor = detached();
        let cr = open(&cursor, false).await;
        assert!(!cr.is_self_closed(), "open after acquisition");
        assert!(stack_ids().contains(&cr.id()));

        cr.close().await.unwrap();
        assert!(cr.is_self_closed());
        assert!(!stack_ids().contains(&cr.id()));

        // closing again is a no-op (like the Python: `if self._closed: return`)
        cr.close().await.unwrap();
        assert!(!stack_ids().contains(&cr.id()));
    }

    #[tokio::test]
    async fn test_execute_on_a_closed_underlying_cursor() {
        let _guard = STACK_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        // the detached cursor is closed, so the test cursor reports closed and
        // refuses to execute (psycopg2.InterfaceError in the Python)
        let cursor = detached();
        let cr = open(&cursor, false).await;
        let err = cr.execute("SELECT 1", &[]).await.unwrap_err();
        assert_eq!(err.to_string(), "Cursor already closed");
        cr.close().await.unwrap();
    }

    #[tokio::test]
    async fn test_commit_and_rollback_without_savepoint() {
        let _guard = STACK_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        let cursor = detached();
        let cr = open(&cursor, false).await;
        // no query ran, the savepoint was never created: commit and rollback
        // are simulated without touching the database
        let queries = Arc::new(AtomicUsize::new(0));
        let queries_rollback = queries.clone();
        cr.prerollback.add(move || {
            let queries = queries_rollback.clone();
            Box::pin(async move {
                queries.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        });
        cr.rollback().await.unwrap();
        assert_eq!(queries.load(Ordering::SeqCst), 1, "prerollback hooks ran");
        // commit clears the rollback hooks, then runs the postcommit ones
        let queries_commit = queries.clone();
        cr.postcommit.add(move || {
            let queries = queries_commit.clone();
            Box::pin(async move {
                queries.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        });
        cr.commit().await.unwrap();
        assert_eq!(queries.load(Ordering::SeqCst), 2, "postcommit hooks ran");
        cr.close().await.unwrap();
    }

    #[tokio::test]
    async fn test_now_is_cached_locally() {
        let _guard = STACK_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        let cursor = detached();
        let cr = open(&cursor, false).await;
        let now = cr.now();
        // the second call returns the cached value (no query, no clock move)
        assert_eq!(cr.now(), now);
        // commit resets `_now`, like the Python
        cr.commit().await.unwrap();
        let _ = cr.now();
        cr.close().await.unwrap();
    }

    #[tokio::test]
    async fn test_flush_runs_precommit_hooks() {
        let _guard = STACK_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        let cursor = detached();
        let cr = open(&cursor, false).await;
        let runs = Arc::new(AtomicUsize::new(0));
        let runs2 = runs.clone();
        cr.precommit.add(move || {
            let runs = runs2.clone();
            Box::pin(async move {
                runs.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        });
        cr.flush().await.unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // the hooks were consumed: a second flush does not run them
        cr.flush().await.unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        cr.close().await.unwrap();
    }

    #[tokio::test]
    async fn test_out_of_order_close_warns_but_unwinds() {
        let _guard = STACK_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        let cursor = detached();
        let outer = open(&cursor, true).await;
        let inner = open(&cursor, true).await;
        // closing the outer cursor first: the stack pops the wrong entry (the
        // inner one) and warns (the Python logs the same warning)
        outer.close().await.unwrap();
        assert_eq!(stack_ids(), [outer.id()], "the outer entry stays until closed");
        inner.close().await.unwrap();
        assert!(stack_ids().is_empty());
    }

    #[tokio::test]
    async fn test_readonly_stack_rule_without_savepoint() {
        let _guard = STACK_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        let cursor = detached();
        // a read/write cursor over a readonly one is only rejected when the
        // readonly one holds a savepoint; with none (no query ran) it opens
        let first = open(&cursor, true).await;
        let second = open(&cursor, false).await;
        assert!(first.readonly());
        assert!(!second.readonly());
        second.close().await.unwrap();
        first.close().await.unwrap();
        assert!(stack_ids().is_empty());
    }

    #[tokio::test]
    async fn test_transaction_hook_is_flushed() {
        let _guard = STACK_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        let cursor = detached();
        let cr = open(&cursor, false).await;
        struct CountingHooks(Arc<AtomicUsize>);
        impl CursorHooks for CountingHooks {
            fn flush(&self) -> odoo::sql_db::BoxFuture<'_, ()> {
                Box::pin(async {
                    self.0.fetch_add(1, Ordering::SeqCst);
                })
            }
            fn save_state(&self) -> odoo::sql_db::BoxFuture<'_, ()> {
                Box::pin(async {})
            }
            fn restore_state(&self) -> odoo::sql_db::BoxFuture<'_, ()> {
                Box::pin(async {})
            }
            fn merge_state(&self) -> odoo::sql_db::BoxFuture<'_, ()> {
                Box::pin(async {})
            }
        }
        let flushes = Arc::new(AtomicUsize::new(0));
        cr.set_transaction(Some(Arc::new(CountingHooks(flushes.clone()))));
        cr.flush().await.unwrap();
        assert_eq!(flushes.load(Ordering::SeqCst), 1);
        cr.close().await.unwrap();
    }

    #[tokio::test]
    async fn test_mark_closed() {
        let _guard = STACK_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        let cursor = detached();
        let cr = open(&cursor, false).await;
        assert!(!cr.is_self_closed());
        // what `common.check_cursor_stack` writes on a cursor that failed to
        // close (common.py:1376-1377): `cursor._closed = True`, then the stack
        // is emptied
        cr.mark_closed();
        assert!(cr.is_self_closed());
        assert!(cr.is_closed());
        TestCursor::clear_cursors_stack();
        assert!(stack_ids().is_empty());
    }
}
