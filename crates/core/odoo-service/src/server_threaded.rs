//! Port of `odoo/service/server.py` lines 259-770 (unit: service-threaded):
//! `ThreadedServer` and `GeventServer`, the two socket servers of the
//! threaded and evented (`--gevent`) workers, together with the
//! `CommonServer` bits they inherit — held by [`CommonServerFields`] until
//! the integrator swaps in `crate::server::CommonServer` (unit
//! service-server).
//!
//! Runtime mapping (see docs/HTTP_DESIGN.md §9/§11): the HTTP serving of the
//! Python source (`HTTPSocket`, gevent's `StreamServer`, the raw socket
//! accept loops) is the axum server of `odoo-http` (unit http-server) — every
//! place that would serve a connection is a `todo!()` naming that unit.
//! gevent's greenlets are tokio tasks; `threading.Thread`/`Event` are tokio
//! tasks and a shared atomic; the signals are `tokio::signal` listeners
//! polled by `run()`'s wait loop.

use std::future::Future;
use std::io::Write;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::future::BoxFuture;
use odoo::config::{self, Config};
use odoo::netsvc::Logger;
use odoo::prelude::*;
use odoo::sql_db;
use odoo_tools::misc::{dumpstacks, mute_logger, OrderedSet};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

use crate::server::{cron_database_list, current_process_memory, os_getppid};

/// `SLEEP_INTERVAL = 60` — 1 min.
pub const SLEEP_INTERVAL: f64 = 60.0;

/// `GEVENT_STOP_TIMEOUT = 60`.
pub const GEVENT_STOP_TIMEOUT: u64 = 60;

/// The `server_phoenix` global of server.py:1419 — set by the SIGHUP
/// handlers, read by `ThreadedServer.stop` and the module-level `start()`.
/// Owned by unit service-server; the integrator replaces these accessors with
/// `crate::server`'s flag.
static SERVER_PHOENIX: AtomicBool = AtomicBool::new(false);

/// `server_phoenix`.
pub fn server_phoenix() -> bool {
    SERVER_PHOENIX.load(Ordering::SeqCst)
}

/// `server_phoenix = value`.
pub fn set_server_phoenix(value: bool) {
    SERVER_PHOENIX.store(value, Ordering::SeqCst);
}

/// `time.time()`.
fn time_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// Lock helper: recover from a poisoned lock (a `todo!()` gap or a panic in a
/// server thread must not wedge the rest of the process).
fn lock_ok<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|p| p.into_inner())
}

// ---------------------------------------------------------------------------
// Signals (`signal.SIGINT`, ... and the handler outcomes)
// ---------------------------------------------------------------------------

/// The signals `signal_handler` knows. SIGHUP is the Windows shim (`-1`) of
/// the Python source: it only exists as a handler key here, no listener is
/// armed for it outside unix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    SigInt,
    SigTerm,
    SigHup,
    SigXcpu,
    SigChld,
    SigQuit,
    SigUsr1,
    SigUsr2,
}

/// The outcome of `signal_handler(sig, frame)`. The Python handler raises
/// `KeyboardInterrupt` (interrupting `run()`'s wait loop) or calls
/// `os._exit(0)`; a Rust handler returns the action instead of raising.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalAction {
    /// nothing to do (the SIGCHLD registration, for instance)
    None,
    /// return quietly (a pending shutdown/restart swallows the signal)
    Ignore,
    /// the Python `raise KeyboardInterrupt()`: stop the wait loop
    Interrupt,
    /// the Python `os._exit(code)`
    Exit(i32),
}

/// `threading.Event` (only `set()`/`is_set()` are used): a shared atomic flag.
#[derive(Debug, Clone, Default)]
pub struct StopEvent(Arc<AtomicBool>);

impl StopEvent {
    pub fn new() -> StopEvent {
        StopEvent(Arc::new(AtomicBool::new(false)))
    }

    /// `event.set()`.
    pub fn set(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// `event.is_set()`.
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// The armed signal listeners of `start()` (the `signal.signal(...)` calls):
/// Rust installs no callbacks, `run()`'s wait loop polls these streams
/// through [`wait_signal`]. Each armed entry is a looping future owning its
/// listener (the OS handler is installed when the listener is created, like
/// `signal.signal(sig, handler)` — even before the first poll); `None`
/// entries are the signals the Python source does *not* install, which keep
/// their default disposition.
pub struct SignalStreams {
    /// SIGINT — `SignalKind::interrupt` on unix, the
    /// `win32api.SetConsoleCtrlHandler` equivalent
    /// (`tokio::signal::windows::ctrl_c`) on nt.
    pub sigint: Option<BoxFuture<'static, ()>>,
    /// SIGTERM (installed by `ThreadedServer.start` only).
    #[cfg(unix)]
    pub sigterm: Option<BoxFuture<'static, ()>>,
    /// SIGHUP (installed by `ThreadedServer.start` only).
    #[cfg(unix)]
    pub sighup: Option<BoxFuture<'static, ()>>,
    /// SIGCHLD (installed by `ThreadedServer.start` only; the handler does
    /// nothing).
    #[cfg(unix)]
    pub sigchld: Option<BoxFuture<'static, ()>>,
    /// SIGQUIT → `dumpstacks` (both servers, posix only).
    #[cfg(unix)]
    pub sigquit: Option<BoxFuture<'static, ()>>,
    /// SIGUSR1/SIGUSR2 → `log_ormcache_stats` (both servers, posix only).
    #[cfg(unix)]
    pub sigusr1: Option<BoxFuture<'static, ()>>,
    #[cfg(unix)]
    pub sigusr2: Option<BoxFuture<'static, ()>>,
}

#[cfg(unix)]
fn arm_signal(kind: tokio::signal::unix::SignalKind) -> OdooResult<BoxFuture<'static, ()>> {
    let mut signal = tokio::signal::unix::signal(kind)
        .map_err(|e| OdooError::internal(format!("signal: {e}")))?;
    Ok(Box::pin(async move {
        loop {
            signal.recv().await;
        }
    }))
}

/// The SIGINT listener (`ctrl_c`) for every platform.
fn arm_sigint() -> OdooResult<BoxFuture<'static, ()>> {
    #[cfg(unix)]
    {
        arm_signal(tokio::signal::unix::SignalKind::interrupt())
    }
    #[cfg(windows)]
    {
        let mut stream = tokio::signal::windows::ctrl_c()
            .map_err(|e| OdooError::internal(format!("signal: {e}")))?;
        Ok(Box::pin(async move {
            loop {
                let _ = stream.recv().await;
            }
        }))
    }
}

impl SignalStreams {
    /// The handlers `ThreadedServer.start` installs.
    fn threaded() -> OdooResult<SignalStreams> {
        let sigint = Some(arm_sigint()?);
        #[cfg(unix)]
        {
            Ok(SignalStreams {
                sigint,
                sigterm: Some(arm_signal(tokio::signal::unix::SignalKind::terminate())?),
                sighup: Some(arm_signal(tokio::signal::unix::SignalKind::hangup())?),
                sigchld: Some(arm_signal(tokio::signal::unix::SignalKind::child())?),
                // SIGXCPU is handled by `signal_handler` but no listener is
                // armed: `SignalKind` has no cpu_limit constructor and the
                // signal number needs the libc crate.
                sigquit: Some(arm_signal(tokio::signal::unix::SignalKind::quit())?),
                sigusr1: Some(arm_signal(tokio::signal::unix::SignalKind::user_defined1())?),
                sigusr2: Some(arm_signal(tokio::signal::unix::SignalKind::user_defined2())?),
            })
        }
        #[cfg(not(unix))]
        Ok(SignalStreams { sigint })
    }

    /// The handlers `GeventServer.start` installs (posix only, like Python:
    /// SIGINT → `sigint_handler`, SIGQUIT → `dumpstacks`, SIGUSR1/SIGUSR2 →
    /// `log_ormcache_stats`; everything else keeps its default disposition).
    #[cfg(unix)]
    fn gevent() -> OdooResult<SignalStreams> {
        Ok(SignalStreams {
            sigint: Some(arm_sigint()?),
            sigterm: None,
            sighup: None,
            sigchld: None,
            sigquit: Some(arm_signal(tokio::signal::unix::SignalKind::quit())?),
            sigusr1: Some(arm_signal(tokio::signal::unix::SignalKind::user_defined1())?),
            sigusr2: Some(arm_signal(tokio::signal::unix::SignalKind::user_defined2())?),
        })
    }
}

/// Poll the armed listeners; resolves with the signal that fired. `None`
/// entries are not armed (the `nt` branches of the Python source) and are
/// skipped. The listeners are looping futures owning their `Signal`, so
/// recreating the polls on every loop iteration loses nothing.
async fn wait_signal(streams: &mut SignalStreams) -> Signal {
    let mut signals: Vec<(Signal, BoxFuture<'_, ()>)> = Vec::new();
    for (sig, stream) in [
        (Signal::SigInt, &mut streams.sigint),
        #[cfg(unix)]
        (Signal::SigTerm, &mut streams.sigterm),
        #[cfg(unix)]
        (Signal::SigHup, &mut streams.sighup),
        #[cfg(unix)]
        (Signal::SigChld, &mut streams.sigchld),
        #[cfg(unix)]
        (Signal::SigQuit, &mut streams.sigquit),
        #[cfg(unix)]
        (Signal::SigUsr1, &mut streams.sigusr1),
        #[cfg(unix)]
        (Signal::SigUsr2, &mut streams.sigusr2),
    ] {
        if let Some(stream) = stream {
            signals.push((sig, Box::pin(async move { stream.as_mut().await; })));
        }
    }
    if signals.is_empty() {
        std::future::pending::<Signal>().await
    } else {
        let futures = signals
            .into_iter()
            .map(|(sig, fut)| Box::pin(async move { fut.await; sig }));
        let (sig, _index, _rest) = futures::future::select_all(futures).await;
        sig
    }
}

// ---------------------------------------------------------------------------
// The thread table (`threading.enumerate()` plus the attributes the Python
// source attaches to its Thread objects)
// ---------------------------------------------------------------------------

/// `thread.type`: the kinds the server code looks for. `Cron` is attached by
/// `cron_spawn`; `Http`/`Websocket` are the values `process_limit` and
/// `run`'s wait loop check (the Python http machinery sets them on the
/// request threads).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadType {
    Cron,
    Http,
    Websocket,
    Other,
}

/// The thread attributes the Python source reads: `name`, `daemon`, `ident`
/// plus the attributes it sets (`type`, `start_time`, `processing_http`).
/// They live in a registry — this port's `threading.enumerate()`.
#[derive(Debug, Clone)]
pub struct ThreadMeta {
    /// `thread.ident`.
    pub ident: u64,
    /// `thread.name`.
    pub name: String,
    /// `thread.daemon`.
    pub daemon: bool,
    /// `thread.type`.
    pub type_: ThreadType,
    /// `thread.start_time`, set while the thread processes a job
    /// (`cron_thread` brackets `IrCron._process_jobs` with it).
    pub start_time: Option<f64>,
    /// `thread.processing_http` (`http_client_thread`).
    pub processing_http: bool,
}

struct RegistryEntry {
    meta: ThreadMeta,
    /// the OS thread identity, when the entry stands for a real thread
    /// ([`register_current_thread`]).
    std_id: Option<std::thread::ThreadId>,
    /// the spawned task, when the entry was created by [`spawn_daemon_task`].
    handle: Option<tokio::task::JoinHandle<()>>,
}

static THREAD_REGISTRY: Mutex<Vec<RegistryEntry>> = Mutex::new(Vec::new());
static THREAD_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_ident() -> u64 {
    THREAD_SEQ.fetch_add(1, Ordering::Relaxed)
}

fn thread_meta(ident: u64, name: &str, daemon: bool, type_: ThreadType) -> ThreadMeta {
    ThreadMeta {
        ident,
        name: name.to_string(),
        daemon,
        type_,
        start_time: None,
        processing_http: false,
    }
}

/// `threading.current_thread().ident`: the ident of the calling thread,
/// registering it on first use. An unknown thread registers as a daemon
/// `Other` — the tokio worker threads, which the join loop of `stop()` must
/// not wait for.
pub fn current_thread_ident() -> u64 {
    let thread = std::thread::current();
    let std_id = thread.id();
    let mut registry = lock_ok(&THREAD_REGISTRY);
    if let Some(entry) = registry.iter().find(|entry| entry.std_id == Some(std_id)) {
        return entry.meta.ident;
    }
    let name = thread.name().unwrap_or("thread").to_string();
    let ident = next_ident();
    registry.push(RegistryEntry {
        std_id: Some(std_id),
        handle: None,
        meta: thread_meta(ident, &name, true, ThreadType::Other),
    });
    ident
}

/// Register the calling thread under an explicit name and kind (the
/// `MainThread` entry of `ThreadedServer.__init__`). Returns the existing
/// ident when the thread was already registered.
pub fn register_current_thread(name: &str, daemon: bool, type_: ThreadType) -> u64 {
    let std_id = std::thread::current().id();
    let mut registry = lock_ok(&THREAD_REGISTRY);
    if let Some(entry) = registry.iter().find(|entry| entry.std_id == Some(std_id)) {
        return entry.meta.ident;
    }
    let ident = next_ident();
    registry.push(RegistryEntry {
        std_id: Some(std_id),
        handle: None,
        meta: thread_meta(ident, name, daemon, type_),
    });
    ident
}

/// Register a request task under its own ident (the Python request threads of
/// the executor pool; a tokio task is not an OS thread, so the entry carries
/// no handle and is freed by [`drop_thread`] — the `finally` of
/// `http_client_thread`).
pub fn register_thread(name: &str, daemon: bool, type_: ThreadType) -> u64 {
    let ident = next_ident();
    lock_ok(&THREAD_REGISTRY).push(RegistryEntry {
        std_id: None,
        handle: None,
        meta: thread_meta(ident, name, daemon, type_),
    });
    ident
}

/// `threading.Thread(target=..., name=..., daemon=True).start()` (plus
/// `t.type = type_`): spawn the task on the tokio runtime — the Python
/// threads are daemon threads that run forever — and register it. The name
/// lives in the registry only: tokio task names need the unstable
/// `task::Builder` (tokio_unstable).
pub fn spawn_daemon_task(
    name: &str,
    type_: ThreadType,
    fut: impl Future<Output = ()> + Send + 'static,
) -> u64 {
    let ident = next_ident();
    let handle = tokio::spawn(fut);
    lock_ok(&THREAD_REGISTRY).push(RegistryEntry {
        std_id: None,
        handle: Some(handle),
        meta: thread_meta(ident, name, true, type_),
    });
    ident
}

/// `thread.start_time = ...` (`cron_thread` brackets its jobs with it).
pub fn set_thread_start_time(ident: u64, start_time: Option<f64>) {
    let mut registry = lock_ok(&THREAD_REGISTRY);
    if let Some(entry) = registry.iter_mut().find(|entry| entry.meta.ident == ident) {
        entry.meta.start_time = start_time;
    }
}

/// `current_thread.processing_http = ...` (`http_client_thread`).
pub fn set_thread_processing_http(ident: u64, processing_http: bool) {
    let mut registry = lock_ok(&THREAD_REGISTRY);
    if let Some(entry) = registry.iter_mut().find(|entry| entry.meta.ident == ident) {
        entry.meta.processing_http = processing_http;
    }
}

/// `thread.is_alive()`: registered and not finished. Entries without a task
/// handle are alive until [`drop_thread`]; an unknown ident is a dead thread.
pub fn thread_is_alive(ident: u64) -> bool {
    let registry = lock_ok(&THREAD_REGISTRY);
    match registry.iter().find(|entry| entry.meta.ident == ident) {
        Some(entry) => match &entry.handle {
            Some(handle) => !handle.is_finished(),
            None => true,
        },
        None => false,
    }
}

/// `threading.enumerate()`: the metadata snapshot of the live threads —
/// finished tasks are reaped (a finished thread left Python's enumerate
/// list).
pub fn enumerate_threads() -> Vec<ThreadMeta> {
    let mut registry = lock_ok(&THREAD_REGISTRY);
    registry.retain(|entry| entry.handle.as_ref().map_or(true, |handle| !handle.is_finished()));
    registry.iter().map(|entry| entry.meta.clone()).collect()
}

/// Remove a task's entry (the thread leaving the enumerate list when its
/// `finally` runs).
pub fn drop_thread(ident: u64) {
    lock_ok(&THREAD_REGISTRY).retain(|entry| entry.meta.ident != ident);
}

// ---------------------------------------------------------------------------
// CommonServer
// ---------------------------------------------------------------------------

/// The WSGI application parameter of `CommonServer.__init__(app)`
/// (`odoo.http.router.root` in the Python source). Serving it is the axum
/// server of `odoo-http` (unit http-server); this placeholder carries
/// nothing.
pub type Application = ();

/// `CommonServer._on_stop_funcs`.
static ON_STOP_FUNCS: Mutex<Vec<Box<dyn Fn() + Send + Sync>>> = Mutex::new(Vec::new());

/// `CommonServer.on_stop(func)`: register a cleanup function to be executed
/// when the server stops.
pub fn on_stop(func: impl Fn() + Send + Sync + 'static) {
    lock_ok(&ON_STOP_FUNCS).push(Box::new(func));
}

/// The fields `CommonServer.__init__` sets, mirrored here so this unit
/// compiles on its own. The integrator replaces the `common` field of both
/// servers with `crate::server::CommonServer` (unit service-server), which
/// sets the same attributes.
#[derive(Debug)]
pub struct CommonServerFields {
    /// `self.app`.
    pub app: Application,
    /// `self.interface`: `config['http_interface'] or '0.0.0.0'`.
    pub interface: String,
    /// `self.port`: `config['http_port']` (ThreadedServer) or
    /// `config['gevent_port']` (GeventServer); 0 means "bind an ephemeral
    /// port and write it back" (atomic: `http_server_thread` rewrites it).
    pub port: AtomicI64,
    /// `self.pid`.
    pub pid: u32,
    /// `self.logger`: `_logger.getChild('ThreadedServer')`.
    pub logger: Logger,
}

impl CommonServerFields {
    /// `CommonServer.__init__(app)` reading an explicit `Config` (the tests
    /// inject one instead of mutating the global configuration).
    fn from_config(config: &Config, class_name: &str, app: Application) -> CommonServerFields {
        CommonServerFields {
            app,
            // config['http_interface'] or '0.0.0.0'
            interface: if config.http_interface.is_empty() {
                "0.0.0.0".to_string()
            } else {
                config.http_interface.clone()
            },
            port: AtomicI64::new(config.http_port),
            pid: std::process::id(),
            // _logger.getChild(class_name) — _logger is
            // logging.getLogger('odoo.service.server')
            logger: Logger::new(format!("odoo.service.server.{class_name}")),
        }
    }

    /// `self.port`.
    pub fn port(&self) -> i64 {
        self.port.load(Ordering::SeqCst)
    }

    /// `self.port = port`.
    pub fn set_port(&self, port: i64) {
        self.port.store(port, Ordering::SeqCst);
    }

    /// `CommonServer.close_socket(sock)`: close a socket instance cleanly.
    ///
    /// `sock`: the network socket to close.
    pub fn close_socket(&self, sock: std::net::TcpStream) -> std::io::Result<()> {
        match sock.shutdown(std::net::Shutdown::Both) {
            Ok(()) => {}
            // errno.EBADF (Werkzeug > 0.9.6 closes the socket itself): not
            // representable — the stream is open by construction.
            // On OSX, socket shutdowns both sides if any side closes it
            // causing an error 57 'Socket is not connected' on shutdown
            // of the other side (or something), see
            // http://bugs.python.org/issue4397
            // note: stdlib fixed test, not behavior
            Err(e) if e.kind() == std::io::ErrorKind::NotConnected
                && (cfg!(target_os = "macos") || cfg!(windows)) => {}
            Err(e) => return Err(e),
        }
        // sock.close() — dropping the stream closes it.
        drop(sock);
        Ok(())
    }

    /// `CommonServer.stop()`: run the registered on-stop functions.
    pub fn stop(&self) {
        // Take the functions out so a cleanup may register new ones (the
        // Python list is never cleared: they stay registered).
        let funcs = std::mem::take(&mut *lock_ok(&ON_STOP_FUNCS));
        for func in &funcs {
            self.logger.debug(format!("on_close call {func:p}"));
            // except Exception: warning("Exception in %s", func.__name__)
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| func())).is_err() {
                self.logger.warning(format!("Exception in {func:p}"));
            }
        }
        lock_ok(&ON_STOP_FUNCS).extend(funcs);
    }
}

// ---------------------------------------------------------------------------
// Helpers the servers share
// ---------------------------------------------------------------------------

/// The `socket.create_server((interface, port), family=AF_INET6 if ':' in
/// http_interface else AF_INET, ...)` bind address, in the form
/// `SocketAddr::from_str` accepts (`::` is the dual-stack unspecified
/// address, Python's `dualstack_ipv6`).
fn bind_address(interface: &str, port: u16) -> OdooResult<SocketAddr> {
    let host = if interface.contains(':') {
        format!("[{interface}]")
    } else {
        interface.to_string()
    };
    format!("{host}:{port}")
        .parse()
        .map_err(|e| OdooError::internal(format!("invalid bind address {interface}:{port}: {e}")))
}

/// The `time.time() - SLEEP_INTERVAL > check_all_time` test of `cron_thread`:
/// is the full database list older than one sleep interval?
fn check_all_due(check_all_time: f64, now: f64) -> bool {
    now - SLEEP_INTERVAL > check_all_time
}

/// The databases to poll for jobs on this beat (the `db_names` computation of
/// `cron_thread`): with `check_all`, the notified databases that still exist
/// first, then all the others in list order; without it, only the notified
/// databases (`None` when there is none — the loop `continue`s).
fn cron_databases_this_beat(
    notified: &OrderedSet<String>,
    all_db_names: &OrderedSet<String>,
    check_all: bool,
) -> Option<Vec<String>> {
    if check_all {
        // process notified databases first, then the other ones
        let mut db_names: Vec<String> = notified
            .iter()
            .filter(|db| all_db_names.contains(db))
            .cloned()
            .collect();
        db_names.extend(all_db_names.iter().filter(|db| !notified.contains(db)).cloned());
        Some(db_names)
    } else {
        // restrict to notified databases only
        let db_names = notified.and(all_db_names); // intersection
        if db_names.is_empty() {
            None
        } else {
            Some(db_names.iter().cloned().collect())
        }
    }
}

/// The names of the cron threads (`odoo.service.cron.cron{i}` for `i` in
/// `0..config['max_cron_threads']`) — the spawn loop of `cron_spawn`.
fn cron_thread_names() -> Vec<String> {
    (0..config::config().max_cron_threads)
        .map(|i| format!("odoo.service.cron.cron{i}"))
        .collect()
}

/// The `config['test_enable'] or (config['http_enable'] and not stop)` test
/// of `start()`: whether the http daemon is spawned.
fn http_spawn_requested(stop: bool) -> bool {
    let config = config::config();
    config.test_enable || (config.http_enable && !stop)
}

/// The `except BaseException` of `http_server_thread`/`http_client_thread`:
/// `_logger.critical("Thread %s (%s) Exception occurred, quitting...", ...)`.
fn log_thread_critical(cause: &str) {
    let thread = std::thread::current();
    log::error!(
        "Thread {} ({:?}) Exception occurred, quitting...: {}",
        thread.name().unwrap_or("?"),
        thread.id(),
        cause
    );
}

// ---------------------------------------------------------------------------
// ThreadedServer
// ---------------------------------------------------------------------------

/// `ThreadedServer(CommonServer)` — the default server (`--workers 0`): a
/// pool of request tasks bounded by `config.max_http_threads` and
/// `config['max_cron_threads']` cron tasks.
pub struct ThreadedServer {
    /// the `CommonServer` attributes (`app`, `interface`, `port`, `pid`,
    /// `logger`) — mirrored until the integrator swaps in
    /// `crate::server::CommonServer`.
    pub common: CommonServerFields,
    /// `self.main_thread_id` (`threading.current_thread().ident`).
    pub main_thread_id: u64,
    /// Variable keeping track of the number of calls to the signal handler
    /// defined below. This variable is monitored by ``quit_on_signals()``.
    pub quit_signals_received: AtomicU32,
    /// True only while run()'s signal wait-loop is active. A SIGHUP that
    /// arrives before the loop (start/preload/cron_spawn) or during teardown
    /// must not raise KeyboardInterrupt: that would escape run() and kill the
    /// process (130/129) instead of restarting cleanly.
    pub running: AtomicBool,
    /// `self.stop_event` (`threading.Event`).
    pub stop_event: StopEvent,
    /// `self.limits_reached_threads` — the idents of the threads that hit a
    /// limit (`threading.current_thread()` objects in Python).
    limits_reached_threads: Mutex<OrderedSet<u64>>,
    /// `self.limit_reached_time`.
    limit_reached_time: Mutex<Option<f64>>,
    /// The signal listeners armed by `start()` (the `signal.signal` calls),
    /// taken by `run()`'s wait loop.
    signals: Mutex<Option<SignalStreams>>,
}

impl ThreadedServer {
    /// `__init__(app)`.
    pub fn new(app: Application) -> ThreadedServer {
        ThreadedServer::from_config(&config::config(), app)
    }

    /// [`ThreadedServer::new`] reading an explicit `Config` (the tests inject
    /// one instead of mutating the global configuration).
    fn from_config(config: &Config, app: Application) -> ThreadedServer {
        ThreadedServer {
            common: CommonServerFields::from_config(config, "ThreadedServer", app),
            main_thread_id: register_current_thread("MainThread", false, ThreadType::Other),
            quit_signals_received: AtomicU32::new(0),
            running: AtomicBool::new(false),
            stop_event: StopEvent::new(),
            limits_reached_threads: Mutex::new(OrderedSet::new(Vec::new())),
            limit_reached_time: Mutex::new(None),
            signals: Mutex::new(None),
        }
    }

    /// `signal_handler(sig, frame)`.
    ///
    /// The Python handler raises `KeyboardInterrupt` or calls `os._exit(0)`;
    /// here the outcomes are returned ([`SignalAction::Interrupt`] /
    /// [`SignalAction::Exit`]) and performed by the wait loop of `run()`.
    pub fn signal_handler(&self, sig: Signal) -> SignalAction {
        match sig {
            Signal::SigInt | Signal::SigTerm => {
                // shutdown on kill -INT or -TERM
                let received = self.quit_signals_received.fetch_add(1, Ordering::SeqCst) + 1;
                if received > 1 {
                    // logging.shutdown was already called at this point.
                    let _ = write!(std::io::stderr(), "Forced shutdown.\n");
                    return SignalAction::Exit(0);
                }
                // interrupt run() to start shutdown
                SignalAction::Interrupt // raise KeyboardInterrupt()
            }
            Signal::SigXcpu => {
                let _ = write!(std::io::stderr(), "CPU time limit exceeded! Shutting down immediately\n");
                let _ = std::io::stderr().flush();
                SignalAction::Exit(0)
            }
            Signal::SigHup => {
                if self.quit_signals_received.load(Ordering::SeqCst) != 0 {
                    // A shutdown or phoenix restart is already pending. One file
                    // change can emit several FS events, so a duplicate SIGHUP may
                    // land during the teardown/_reexec path, which runs outside the
                    // wait-loop's try/except; raising there would escape run(). The
                    // pending restart reloads fresh code anyway.
                    return SignalAction::Ignore;
                }
                // restart on kill -HUP
                set_server_phoenix(true);
                self.quit_signals_received.fetch_add(1, Ordering::SeqCst);
                if !self.running.load(Ordering::SeqCst) {
                    // SIGHUP during the startup section, before the wait-loop: don't
                    // raise (it would escape run()). quit_signals_received is now set,
                    // so the loop exits at once when reached and the restart proceeds.
                    return SignalAction::Ignore;
                }
                // interrupt run() to start shutdown
                SignalAction::Interrupt // raise KeyboardInterrupt()
            }
            // SIGCHLD — registered by start(), the handler does nothing.
            _ => SignalAction::None,
        }
    }

    /// Drive `signal_handler(sig)` for the wait loop: perform the exit action
    /// (Python `os._exit`), report whether the loop must stop (Python: the
    /// handler raised `KeyboardInterrupt`).
    fn dispatch_signal(&self, sig: Signal) -> bool {
        match self.signal_handler(sig) {
            SignalAction::Exit(code) => {
                std::process::exit(code);
            }
            SignalAction::Interrupt => true,
            SignalAction::Ignore | SignalAction::None => false,
        }
    }

    /// `process_limit()`: check the memory and real-time limits of the
    /// running threads.
    pub fn process_limit(&self) {
        // memory = memory_info(psutil.Process(os.getpid()))
        let memory = current_process_memory();
        self.process_limit_with(&config::config(), memory, &enumerate_threads(), time_now(), &thread_is_alive);
    }

    /// [`ThreadedServer::process_limit`] with the process memory, the thread
    /// table, the clock and the liveness test injected.
    pub fn process_limit_with(
        &self,
        config: &Config,
        memory: u64,
        threads: &[ThreadMeta],
        now: f64,
        is_alive: &dyn Fn(u64) -> bool,
    ) {
        if config.limit_memory_soft > 0 && memory > config.limit_memory_soft as u64 {
            self.common.logger.warning(format!("Server memory limit ({memory}) reached."));
            lock_ok(&self.limits_reached_threads).add(current_thread_ident());
        }

        for thread in threads {
            if (!thread.daemon && thread.type_ != ThreadType::Websocket)
                || thread.type_ == ThreadType::Cron
            {
                // We apply the limits on cron threads and HTTP requests,
                // websocket requests excluded.
                if let Some(start_time) = thread.start_time {
                    let thread_execution_time = now - start_time;
                    let mut thread_limit_time_real = config.limit_time_real as f64;
                    if thread.type_ == ThreadType::Cron && config.limit_time_real_cron >= 0 {
                        thread_limit_time_real = config.limit_time_real_cron as f64;
                    }
                    // `if thread_limit_time_real and ...` — 0 disables the check.
                    if thread_limit_time_real != 0.0
                        && thread_execution_time > thread_limit_time_real
                    {
                        self.common.logger.warning(format!(
                            "Thread {0} virtual real time limit ({1}/{2}s) reached.",
                            thread.name,
                            thread_execution_time as i64,
                            thread_limit_time_real as i64
                        ));
                        lock_ok(&self.limits_reached_threads).add(thread.ident);
                    }
                }
            }
        }
        // Clean-up threads that are no longer alive
        // e.g. threads that exceeded their real time,
        // but which finished before the server could restart.
        let mut limits = lock_ok(&self.limits_reached_threads);
        for ident in limits.iter().cloned().collect::<Vec<_>>() {
            if !is_alive(ident) {
                limits.discard(&ident);
            }
        }
        if limits.is_empty() {
            *lock_ok(&self.limit_reached_time) = None;
        } else {
            let mut reached = lock_ok(&self.limit_reached_time);
            if reached.is_none() {
                // self.limit_reached_time = self.limit_reached_time or time.time()
                *reached = Some(now);
            }
        }
    }

    /// `cron_thread(number)` — the runner spawned by `cron_spawn`.
    ///
    /// Steve Reich timing style with thundering herd mitigation.
    ///
    /// On startup, all workers bind on a notification channel in
    /// postgres so they can be woken up at will. At worst they wake
    /// up every SLEEP_INTERVAL with a jitter. The jitter creates a
    /// chorus effect that helps distribute on the timeline the moment
    /// when individual worker wake up.
    ///
    /// On NOTIFY, all workers are awaken at the same time, sleeping
    /// just a bit prevents they all poll the database at the exact
    /// same time. This is known as the thundering herd effect.
    async fn cron_thread(&self, number: i64) {
        let cron_logger = Logger::new(format!("{}.cron{number}", self.common.logger.name));
        cron_logger.info("Alive");

        let db_system = config::config().db_system.clone().unwrap_or_else(|| "postgres".into());
        let limit_time_worker_cron = config::config().limit_time_worker_cron;

        // while True: connect, run until the worker's max age, recycle.
        loop {
            // conn = sql_db.db_connect(config['db_system'])
            let conn = match sql_db::db_connect(&db_system, false, false) {
                Ok(conn) => conn,
                Err(e) => {
                    // except BaseException: retry in 5 seconds
                    cron_logger.critical(format!(
                        "Uncaught error in main loop. Retrying in 5 seconds...: {e}"
                    ));
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            };
            let cr = match conn.cursor(None).await {
                Ok(cr) => cr,
                Err(e) => {
                    cron_logger.critical(format!(
                        "Uncaught error in main loop. Retrying in 5 seconds...: {e}"
                    ));
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            };
            // with contextlib.closing(conn.cursor()) as cr: _run_cron(cr)
            match self.run_cron(&cr, &cron_logger, number).await {
                Ok(()) => {
                    // cr._cnx.close() — the pooled connection goes back to the
                    // pool; contextlib.closing closes the cursor.
                    let _ = cr.close().await;
                    cron_logger.info(format!(
                        "Max age ({limit_time_worker_cron}s) reached, recycling pg connection"
                    ));
                }
                Err(e) => {
                    let _ = cr.close().await;
                    // except SystemExit: raise — there is no SystemExit in
                    // Rust; a process exit bypasses this loop (dropped).
                    // except BaseException: retry in 5 seconds
                    cron_logger.critical(format!(
                        "Uncaught error in main loop. Retrying in 5 seconds...: {e}"
                    ));
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    }

    /// The `_run_cron(cr)` nested function of `cron_thread`: LISTEN on
    /// `cron_trigger`, wake on NOTIFY (or every `SLEEP_INTERVAL + number`
    /// seconds) and process the jobs of the notified databases.
    // unreachable_code / unused_mut / unused_variables: the TODO(port) gap
    // below is terminal (the LISTEN/NOTIFY wait of the Python source); the
    // statements around it mirror the Python source.
    #[allow(unreachable_code, unused_mut, unused_variables)]
    async fn run_cron(&self, cr: &sql_db::Cursor, cron_logger: &Logger, number: i64) -> OdooResult<()> {
        // pg_conn = cr._cnx — the raw psycopg2 connection is not exposed by
        // the port's pooled Cursor.
        // LISTEN / NOTIFY doesn't work in recovery mode
        cr.execute("SELECT pg_is_in_recovery()", &[]).await?;
        let in_recovery = cr
            .fetchone()
            .await?
            .and_then(|row| row.into_iter().next())
            .map(|value| value.is_truthy())
            .unwrap_or(false);
        if !in_recovery {
            cr.execute("LISTEN cron_trigger", &[]).await?;
        } else {
            cron_logger.warning("PG cluster in recovery mode, cron trigger not activated");
        }
        cr.commit().await?;

        let mut check_all_time = 0.0; // last time that we listed databases, initialized far in the past
        let mut all_db_names: OrderedSet<String> = OrderedSet::new(Vec::new());
        let alive_time = Instant::now();
        let limit_time_worker_cron = config::config().limit_time_worker_cron as f64;
        while limit_time_worker_cron <= 0.0
            || alive_time.elapsed().as_secs_f64() <= limit_time_worker_cron
        {
            // select.select([pg_conn], [], [], SLEEP_INTERVAL + number), the
            // `time.sleep(number / 100)` jitter, `pg_conn.poll()` and
            // `pg_conn.notifies`: the LISTEN/NOTIFY API of the raw connection
            // has no equivalent through the port's pooled Cursor (a sqlx
            // PgListener through the pool would be needed).
            let notified: OrderedSet<String> = todo!(
                "TODO(port): service/server.py:374 wait on the pg connection (select.select + \
                 poll, timeout SLEEP_INTERVAL + {number}) and collect the cron_trigger \
                 notifies: the sqlx-based Cursor has no notify API"
            );
            let now = time_now();
            let db_names: Vec<String> = if check_all_due(check_all_time, now) {
                // check all databases
                // last time we checked them was `now - SLEEP_INTERVAL`
                check_all_time = now;
                let db_list = cron_database_list().await?;
                all_db_names = OrderedSet::new(db_list);
                cron_databases_this_beat(&notified, &all_db_names, true).unwrap_or_default()
            } else {
                match cron_databases_this_beat(&notified, &all_db_names, false) {
                    Some(db_names) => db_names,
                    None => continue,
                }
            };

            cron_logger.debug(format!("polling for jobs (notified: {notified:?})"));
            for db_name in db_names {
                // thread = threading.current_thread()
                let me = current_thread_ident();
                // thread.start_time = time.time()
                set_thread_start_time(me, Some(time_now()));
                // IrCron._process_jobs(db_name) — called by name through the
                // dynamic dispatch (docs/ORM_DESIGN.md §5): the base addon
                // registers `_process_jobs` on `ir.cron`
                let registry = odoo_orm::registry::Registry::get_or_new(&db_name)?;
                let env = odoo_orm::environments::Environment::new(
                    cr.clone(),
                    odoo::init::SUPERUSER_ID,
                    Object::new(),
                    false,
                    Arc::clone(&registry),
                )?;
                env.model("ir.cron")
                    .call("_process_jobs", &[Value::from(db_name.as_str())], &Object::new())
                    .await?;
                // thread.start_time = None
                set_thread_start_time(me, None);
            }
        }
        Ok(())
    }

    /// `cron_spawn()`: start the above runner function in a daemon thread.
    ///
    /// The thread is a typical daemon thread: it will never quit and must be
    /// terminated when the main process exits - with no consequence (the
    /// processing threads it spawns are not marked daemon).
    pub fn cron_spawn(self: &Arc<Self>) {
        for name in cron_thread_names() {
            let server = Arc::clone(self);
            let number = number_of(&name);
            // t.type = 'cron'
            spawn_daemon_task(&name, ThreadType::Cron, async move {
                server.cron_thread(number).await;
            });
        }
    }

    /// `http_client_thread(client, address, prelude=b'')`: process one
    /// accepted connection on a pool worker. The serve step is the
    /// `HTTPSocket` of odoo-http, run on its own task (the pool permit is
    /// released when this function returns — see the status file).
    async fn http_client_thread(&self, client: tokio::net::TcpStream, address: SocketAddr) {
        // current_thread = threading.current_thread()
        let current = register_thread("odoo.service.http.request", false, ThreadType::Http);
        // current_thread.processing_http = True
        set_thread_processing_http(current, true);
        // timeout to avoid chrome headless preconnect during tests —
        // client.settimeout(5): tokio's TcpStream has no user timeout
        // (socket2 is not a dependency of this crate).
        // http_socket = HTTPSocket(client, address, prelude=prelude)
        // http_socket.process_request()
        let served = tokio::spawn(odoo_http::server::HTTPSocket::new(client, address).process_request());
        let _ = served;
        // finally: client.close() — the stream moved into the serve task;
        // current_thread.processing_http = False — the entry is freed when
        // the serve task finishes
        set_thread_processing_http(current, false);
        drop_thread(current);
    }

    /// `http_server_thread(stop_event)`: bind the interface, then accept
    /// connections until `stop_event` is set, handing each one to the
    /// request pool.
    async fn http_server_thread(self: Arc<Self>, stop_event: StopEvent) {
        // thread_pool = ThreadPoolExecutor(
        //     max_workers=config.max_http_threads,
        //     thread_name_prefix='odoo.service.http.request',
        // )
        let max_http_threads = match config::config().max_http_threads() {
            Ok(max_http_threads) => max_http_threads,
            Err(e) => {
                log_thread_critical(&format!("{e}"));
                return;
            }
        };
        // one permit per concurrent request handler — the executor's
        // max_workers
        let thread_pool = Arc::new(Semaphore::new(max_http_threads.max(0) as usize));

        let listener = if config::config().http_socket_activation() {
            // SD_LISTEN_FDS_START = 3 — socket.fromfd(3, AF_INET, SOCK_STREAM)
            #[cfg(unix)]
            {
                const SD_LISTEN_FDS_START: i32 = 3;
                use std::os::fd::FromRawFd;
                // SAFETY: the fd comes from the socket-activation protocol;
                // from here on this server owns it.
                let listener = unsafe { std::net::TcpListener::from_raw_fd(SD_LISTEN_FDS_START) };
                listener.set_nonblocking(true)?;
                let listener = tokio::net::TcpListener::from_std(listener)
                    .map_err(|e| OdooError::internal(format!("socket activation fromfd: {e}")))?;
                log::info!("HTTP service running through socket activation");
                listener
            }
            #[cfg(not(unix))]
            {
                let _: TcpListener = todo!(
                    "TODO(port): service/server.py:463 socket activation (fd 3 from systemd) \
                     is the unix fd API (socket.fromfd)"
                );
            }
        } else {
            let port = self.common.port() as u16;
            let addr = match bind_address(&self.common.interface, port) {
                Ok(addr) => addr,
                Err(e) => {
                    log_thread_critical(&format!("{e}"));
                    return;
                }
            };
            match TcpListener::bind(addr).await {
                Ok(listener) => listener,
                Err(e) => {
                    log_thread_critical(&format!("bind {addr}: {e}"));
                    return;
                }
            }
        };
        let local = match listener.local_addr() {
            Ok(local) => local,
            Err(e) => {
                log_thread_critical(&format!("getsockname: {e}"));
                return;
            }
        };
        let mut host = local.ip().to_string();
        if host == "::" {
            host = "*".to_string(); // dual stack
        } else if host.contains(':') {
            host = format!("[{host}]");
        }
        let port = local.port();
        if self.common.port() == 0 {
            self.common.set_port(port as i64);
            // self.port = config['http_port'] = port
            config::update_config(|config| config.http_port = port as i64);
        }
        log::info!("HTTP service running on {host}:{port}");

        // server.settimeout(1) — the accept below is polled with a 1s timeout.
        // with thread_pool, server:
        while !stop_event.is_set() {
            match tokio::time::timeout(Duration::from_secs(1), listener.accept()).await {
                Err(_elapsed) => continue, // TimeoutError
                Ok(Err(e)) => {
                    log_thread_critical(&format!("accept: {e}"));
                    return;
                }
                Ok(Ok((client, address))) => {
                    // thread_pool.submit(contextvars.Context().run,
                    //     self.http_client_thread, client, address)
                    let server = Arc::clone(&self);
                    let thread_pool = Arc::clone(&thread_pool);
                    tokio::spawn(async move {
                        let _permit = thread_pool.acquire().await.expect("thread pool closed");
                        server.http_client_thread(client, address).await;
                    });
                }
            }
        }
    }

    /// `http_spawn()`: run `http_server_thread` on a daemon "thread" (a
    /// tokio task here).
    pub fn http_spawn(self: &Arc<Self>) {
        let server = Arc::clone(self);
        let stop_event = self.stop_event.clone();
        spawn_daemon_task("odoo.service.httpd", ThreadType::Other, async move {
            server.http_server_thread(stop_event).await;
        });
    }

    /// `start(stop=False)`.
    pub fn start(self: &Arc<Self>, stop: bool) -> OdooResult<()> {
        self.common.logger.debug("setting signal handlers");
        // Set process memory limit as an extra safeguard
        crate::server::set_limit_memory_hard();
        // os.name == 'posix': SIGINT/SIGTERM/SIGCHLD/SIGHUP/SIGXCPU →
        // signal_handler (SIGXCPU has no listener: see SignalStreams),
        // SIGQUIT → dumpstacks, SIGUSR1/SIGUSR2 → log_ormcache_stats.
        // os.name == 'nt': win32api.SetConsoleCtrlHandler → the armed ctrl_c.
        *lock_ok(&self.signals) = Some(SignalStreams::threaded()?);

        if http_spawn_requested(stop) {
            // some tests need the http daemon to be available...
            self.http_spawn();
        }
        Ok(())
    }

    /// `stop()`: shutdown the WSGI server. Wait for non daemon threads.
    pub async fn stop(&self) -> OdooResult<()> {
        if server_phoenix() {
            self.common.logger.info("Initiating server reload");
        } else {
            self.common.logger.info("Initiating shutdown");
            self.common
                .logger
                .info("Hit CTRL-C again or send a second signal to force the shutdown.");
        }

        let stop_time = time_now();
        self.stop_event.set();

        // super().stop() — the registered on-stop functions
        self.common.stop();

        // Manually join() all threads before calling sys.exit() to allow a second signal
        // to trigger _force_quit() in case some non-daemon threads won't exit cleanly.
        // threading.Thread.join() should not mask signals (at least in python 2.5).
        let me = current_thread_ident();
        self.common.logger.debug(format!("current thread: {me}"));
        let limits = lock_ok(&self.limits_reached_threads).clone();
        for thread in enumerate_threads() {
            self.common
                .logger
                .debug(format!("process {} ({})", thread.name, thread.daemon));
            if thread.ident != me
                && !thread.daemon
                && thread.ident != self.main_thread_id
                && !limits.contains(&thread.ident)
            {
                // We wait for requests to finish, up to 1 second.
                // Need a busyloop here as thread.join() masks signals
                // and would prevent the forced shutdown. Rust has no timed
                // join: poll is_alive every 0.05s, like the Python source.
                while thread_is_alive(thread.ident) && time_now() - stop_time < 1.0 {
                    self.common.logger.debug("join and sleep");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }

        let _log_ctx = if config::config().log_db.as_deref().map_or(false, |db| !db.is_empty()) {
            self.common
                .logger
                .info("Logging uses the database, stop logging then close DB connections");
            // log_ctx = mute_logger('')
            Some(mute_logger(&[""]))
        } else {
            None
        };

        // current_process = psutil.Process(); children =
        // current_process.children(recursive=False) — no process metrics in
        // the port (see osutil::memory_info), so the "A child process was
        // found, pid is %s, process may hang" inventory is not ported.

        // with log_ctx:
        sql_db::close_all().await;
        self.common.logger.debug("--");
        // logging.shutdown() — the log crate has no shutdown step (handlers
        // write synchronously); dropped.
        Ok(())
    }

    /// `run(preload=None, stop=False)`: start the http server and the cron
    /// thread then wait for a signal.
    ///
    /// The first SIGINT or SIGTERM signal will initiate a graceful shutdown
    /// while a second one if any will force an immediate exit.
    pub async fn run(self: Arc<Self>, preload: Option<Vec<String>>, stop: bool) -> OdooResult<i32> {
        // with Registry._lock:
        //     self.start(stop=stop)
        //     rc = preload_registries(preload)
        // — `preload_registries` is async (the port's cursor API is); the
        // registries lock of Python (`Registry._lock`, unit orm-registry) has
        // no equivalent global to hold across the await.
        self.start(stop)?;
        let rc =
            crate::server::preload_registries(preload.as_deref().unwrap_or(&[])).await?;

        if stop {
            if config::config().test_enable {
                // the assertion-report dump: odoo.tests.result._logger,
                // Registry.registries and each registry's _assertion_report
                todo!(
                    "TODO(port): service/server.py:590 the stop-branch test report uses \
                     odoo.tests.result and Registry.registries (unit service-server / tests)"
                );
            }
            self.stop().await?;
            return Ok(rc);
        }

        self.cron_spawn();

        // Wait for a first signal to be handled. (time.sleep will be
        // interrupted by the signal handler — here the select below takes
        // over the sleep.)
        let mut streams = lock_ok(&self.signals)
            .take()
            .ok_or_else(|| OdooError::internal("signal handlers are not installed (run start() first)"))?;

        // Arm the SIGHUP-raises-KeyboardInterrupt path only now, from inside
        // the try that catches it; setting it before the try would leave a
        // one-statement window where the raise escapes run().
        self.running.store(true, Ordering::SeqCst);
        let mut beat = tokio::time::interval(Duration::from_secs(1));
        // Python's loop body runs process_limit() before its first sleep.
        let mut last_limit_check = Instant::now()
            .checked_sub(Duration::from_secs_f64(SLEEP_INTERVAL))
            .unwrap_or_else(Instant::now);

        loop {
            // while self.quit_signals_received == 0
            if self.quit_signals_received.load(Ordering::SeqCst) != 0 {
                break;
            }
            tokio::select! {
                sig = wait_signal(&mut streams) => {
                    match sig {
                        // signal.signal(signal.SIGQUIT, dumpstacks)
                        Signal::SigQuit => dumpstacks(),
                        // signal.signal(signal.SIGUSR1/SIGUSR2, log_ormcache_stats)
                        Signal::SigUsr1 | Signal::SigUsr2 => self.log_ormcache_stats(),
                        other => {
                            if self.dispatch_signal(other) {
                                break; // KeyboardInterrupt: pass
                            }
                        }
                    }
                }
                _ = beat.tick() => {
                    // process_limit() runs once per SLEEP_INTERVAL, or every
                    // second while limits are pending (Python: time.sleep(1)
                    // between the checks).
                    let pending = lock_ok(&self.limit_reached_time).is_some();
                    if pending || last_limit_check.elapsed().as_secs_f64() >= SLEEP_INTERVAL {
                        last_limit_check = Instant::now();
                        self.process_limit();
                        if let Some(limit_reached_time) = *lock_ok(&self.limit_reached_time) {
                            let limits = lock_ok(&self.limits_reached_threads).clone();
                            // has_other_valid_requests = any(
                            //     not t.daemon and
                            //     t not in self.limits_reached_threads
                            //     for t in threading.enumerate()
                            //     if getattr(t, 'type', None) == 'http')
                            let has_other_valid_requests = enumerate_threads().iter().any(|t| {
                                t.type_ == ThreadType::Http && !t.daemon && !limits.contains(&t.ident)
                            });
                            if !has_other_valid_requests
                                || (time_now() - limit_reached_time) > SLEEP_INTERVAL
                            {
                                // We wait there is no processing requests
                                // other than the ones exceeding the limits, up to 1 min,
                                // before asking for a reload.
                                self.common.logger.info(
                                    "Dumping stacktrace of limit exceeding threads before reloading",
                                );
                                // dumpstacks(thread_idents=[...]) — the port's
                                // dumpstacks() has no thread filter (odoo-tools).
                                dumpstacks();
                                self.reload();
                                // `reload` increments `self.quit_signals_received`
                                // and the loop will end after this iteration,
                                // therefore leading to the server stop.
                                // `reload` also sets the `server_phoenix` flag
                                // to tell the server to restart the server after shutting down.
                            }
                            // else: time.sleep(1) — the next 1s tick
                        }
                    }
                }
            }
        }

        // finally: self.running = False (except KeyboardInterrupt: pass)
        self.running.store(false, Ordering::SeqCst);

        self.stop().await?;
        Ok(rc)
    }

    /// `signal.signal(signal.SIGUSR1/SIGUSR2, log_ormcache_stats)` — the
    /// handler lives in odoo/orm/cache.py.
    fn log_ormcache_stats(&self) {
        odoo_orm::cache::log_ormcache_stats();
    }

    /// `reload()`: send ourselves SIGHUP — the handler then sets the phoenix
    /// flag and stops the server.
    pub fn reload(&self) {
        let pid = self.common.pid;
        #[cfg(unix)]
        {
            let result = unsafe { libc::kill(pid as libc::pid_t, libc::SIGHUP) };
            if result != 0 {
                let error = std::io::Error::last_os_error();
                log::error!("os.kill({pid}, SIGHUP) failed: {error}");
            }
        }
        #[cfg(not(unix))]
        {
            let _ = pid;
            todo!(
                "TODO(port): service/server.py:649 os.kill(pid, SIGHUP): SIGHUP is a shim \
                 (-1) on Windows, os.kill is unavailable through std"
            );
        }
    }
}

/// The `number` of a cron thread name (`odoo.service.cron.cron{i}` → `i`),
/// so `cron_spawn`'s loop can hand it to `cron_thread`.
fn number_of(name: &str) -> i64 {
    // split on the non-digits: the first right-hand item is the trailing run
    // of digits
    name.rsplit(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// GeventServer
// ---------------------------------------------------------------------------

/// The `self.httpd` of `GeventServer` (a `gevent.server.StreamServer`
/// serving `http_client_greenlet` with a `gevent.pool.Pool`). The port's
/// equivalent is the axum server of `odoo-http` (unit http-server); this
/// placeholder keeps the stop event the rest of the class interacts with
/// (`sigint_handler`, `stop`, the `httpd_close_override` of `start`).
#[derive(Debug, Clone, Default)]
pub struct GeventHttpd {
    /// `httpd._stop_event`.
    pub stop_event: StopEvent,
}

/// `GeventServer(CommonServer)` — the evented/websocket server
/// (`odoo evented`). gevent is replaced by tokio: the greenlets are tokio
/// tasks, the `StreamServer` is the axum server of `odoo-http` (unit
/// http-server).
pub struct GeventServer {
    /// the `CommonServer` attributes (`app`, `interface`, `port`, `pid`,
    /// `logger`).
    pub common: CommonServerFields,
    /// `self.httpd` (mutex: `start()` replaces the placeholder once the
    /// server is bound).
    pub httpd: Mutex<Option<GeventHttpd>>,
    /// `self.ppid`, set by `watchdog()` (`os.getppid()`); 0 until then.
    pub ppid: AtomicU32,
    /// The signal listeners armed by `start()`; driven by the http server
    /// (unit http-server) until its serve loop exists — nothing reads them in
    /// this unit yet.
    #[allow(dead_code)]
    signals: Mutex<Option<SignalStreams>>,
}

impl GeventServer {
    /// `__init__(app)`.
    pub fn new(app: Application) -> GeventServer {
        GeventServer::from_config(&config::config(), app)
    }

    /// [`GeventServer::new`] reading an explicit `Config` (see
    /// `ThreadedServer::from_config`).
    fn from_config(config: &Config, app: Application) -> GeventServer {
        let mut common = CommonServerFields::from_config(config, "GeventServer", app);
        common.port = AtomicI64::new(config.gevent_port);
        GeventServer {
            common,
            httpd: Mutex::new(None),
            ppid: AtomicU32::new(0),
            signals: Mutex::new(None),
        }
    }

    /// `sigint_handler(sig, frame)`: stop the http server.
    pub fn sigint_handler(&self, _sig: Signal) -> SignalAction {
        if let Some(httpd) = &*lock_ok(&self.httpd) {
            httpd.stop_event.set();
        }
        SignalAction::None
    }

    /// `process_limits()`: restart when the parent changed or the memory
    /// limit is reached.
    pub fn process_limits(&self) {
        // restart = self.process_limits_with(...); if restart: os.kill(self.pid, SIGTERM)
        let restart = self.process_limits_with(
            &config::config(),
            Some(self.ppid.load(Ordering::SeqCst)),
            os_getppid(),
            current_process_memory(),
        );
        if restart {
            // suicide !!
            #[cfg(unix)]
            {
                let pid = self.common.pid;
                let result = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
                if result != 0 {
                    let error = std::io::Error::last_os_error();
                    log::error!("os.kill({pid}, SIGTERM) failed: {error}");
                }
            }
            #[cfg(not(unix))]
            {
                todo!(
                    "TODO(port): service/server.py:674 os.kill(self.pid, SIGTERM): no \
                     process-signal API in std on Windows"
                );
            }
        }
    }

    /// [`GeventServer::process_limits`] with the configuration, the recorded
    /// parent pid (the `self.ppid` of `watchdog`), the current parent pid and
    /// the process memory injected. Returns whether the server must restart
    /// (Python: `os.kill(self.pid, signal.SIGTERM)` — the suicide of
    /// `process_limits`).
    pub fn process_limits_with(
        &self,
        config: &Config,
        ppid: Option<u32>,
        current_ppid: u32,
        memory: u64,
    ) -> bool {
        let mut restart = false;
        if ppid.map_or(true, |ppid| ppid != current_ppid) {
            self.common.logger.warning(format!("Parent changed: {}", self.common.pid));
            restart = true;
        }
        // limit_memory_soft = config['limit_memory_soft_gevent'] or config['limit_memory_soft']
        let limit_memory_soft = config
            .limit_memory_soft_gevent
            .filter(|value| *value != 0)
            .unwrap_or(config.limit_memory_soft);
        if limit_memory_soft != 0 && memory > limit_memory_soft as u64 {
            self.common
                .logger
                .warning(format!("Virtual memory limit reached: {memory}"));
            restart = true;
        }
        restart
    }

    /// `watchdog(beat=4)`: check `process_limits` every `beat` seconds
    /// (`gevent.sleep` is a tokio sleep). Spawned by `start()` on posix.
    pub async fn watchdog(&self, beat: f64) {
        // self.ppid = os.getppid()
        self.ppid.store(os_getppid(), Ordering::SeqCst);
        loop {
            self.process_limits();
            tokio::time::sleep(Duration::from_secs_f64(beat)).await;
        }
    }

    /// `http_client_greenlet(client, address, prelude=b'')`: process one
    /// accepted connection in a greenlet — a tokio task here. The serve step
    /// is the `HTTPSocket` of odoo-http, on its own task like
    /// [`ThreadedServer::http_client_thread`].
    // dead_code: the gevent server is never selected (odoo.evented is always
    // False in the port) and its serving loop is the axum `serve` of odoo-http,
    // which handles the accepted connections itself.
    #[allow(dead_code)]
    async fn http_client_greenlet(&self, client: tokio::net::TcpStream, address: SocketAddr) {
        // from gevent import GreenletExit — a killed task simply stops
        // running in tokio; the two error paths of the Python source (the
        // killed-connection warning and the critical log) belong to the http
        // server's cancellation.
        // http_socket = HTTPSocket(client, address, prelude=prelude)
        // http_socket.process_request()
        // finally: client.close() — the stream moved into the serve task.
        let served =
            tokio::spawn(odoo_http::server::HTTPSocket::new(client, address).process_request());
        let _ = served;
    }

    /// `start()`.
    pub async fn start(self: &Arc<Self>) -> OdooResult<()> {
        // Set process memory limit as an extra safeguard
        crate::server::set_limit_memory_hard();
        #[cfg(unix)]
        {
            // signal.signal(SIGINT, self.sigint_handler)
            // signal.signal(SIGQUIT, dumpstacks)
            // signal.signal(SIGUSR1/SIGUSR2, log_ormcache_stats)
            *lock_ok(&self.signals) = Some(SignalStreams::gevent()?);
            // gevent.spawn(self.watchdog)
            let server = Arc::clone(self);
            spawn_daemon_task(
                "odoo.service.watchdog",
                ThreadType::Other,
                async move { server.watchdog(4.0).await },
            );
        }

        // sock = socket.create_server(
        //     (self.interface, self.port),
        //     family=socket.AF_INET6 if ':' in self.interface else socket.AF_INET,
        //     backlog=128,
        //     reuse_port=hasattr(socket, 'SO_REUSEPORT'),
        //     dualstack_ipv6=self.interface == '::',
        // )
        // sock.setblocking(0)
        // — tokio's TcpListener::bind has no backlog / SO_REUSEPORT /
        // dual-stack knobs (SO_REUSEPORT would need socket2; Deviations).
        let addr = bind_address(&self.common.interface, self.common.port() as u16)?;
        let listener = TcpListener::bind(addr)
            .await
            .map_err(|e| OdooError::internal(format!("cannot bind {addr}: {e}")))?;

        let local = listener
            .local_addr()
            .map_err(|e| OdooError::internal(format!("getsockname: {e}")))?;
        let mut host = local.ip().to_string();
        if host == "::" {
            host = "*".to_string(); // dual stack
        } else if host.contains(':') {
            host = format!("[{host}]");
        }
        let port = local.port();
        if self.common.port() == 0 {
            self.common.set_port(port as i64);
            // self.port = config['gevent_port'] = port
            config::update_config(|config| config.gevent_port = port as i64);
        }

        // self.httpd = gevent.server.StreamServer(
        //     sock, self.http_client_greenlet, spawn=gevent.pool.Pool(),
        // )
        // override StreamServer's `close` to end websocket connections
        // before we wait for all greenlets to finish & kill remaining
        // (httpd_close_override): the http server's shutdown path must call
        // CommonServer::stop (the on_stop functions) after its own close —
        // for the integrator (unit http-server).
        *lock_ok(&self.httpd) = Some(GeventHttpd {
            stop_event: StopEvent::new(),
        });

        self.common
            .logger
            .info(format!("Evented/WebSocket service running on {host}:{port}"));
        // self.httpd.serve_forever(stop_timeout=GEVENT_STOP_TIMEOUT) — the
        // axum serving loop of odoo-http over the bound listener (it serves
        // until the process stops; the stop_timeout, the GreenletExit
        // handling and the httpd_close_override shutdown hook belong to the
        // odoo-http serve loop — see the status file)
        let _ = GEVENT_STOP_TIMEOUT;
        odoo_http::server::serve(listener).await?;
        Ok(())
    }

    /// `stop()`.
    pub async fn stop(&self) -> OdooResult<()> {
        if let Some(httpd) = &*lock_ok(&self.httpd) {
            httpd.stop_event.set();
            // will call super().stop() in StreamServer.close
        } else {
            self.common.stop();
        }
        Ok(())
    }

    /// `run(preload, stop)`.
    pub async fn run(
        self: Arc<Self>,
        preload: Option<Vec<String>>,
        stop: bool,
    ) -> OdooResult<i32> {
        let _ = stop; // unused, as in the Python source
        // if rc := preload_registries(preload): return rc
        let rc = crate::server::preload_registries(preload.as_deref().unwrap_or(&[])).await?;
        if rc != 0 {
            return Ok(rc);
        }
        self.start().await?;
        self.stop().await?;
        self.common.logger.info("Stopped");
        Ok(0)
    }
}

// ---------------------------------------------------------------------------
// Tests — the pure logic of the servers, without sockets, threads or a
// database (the Python doctests of server.py are on the other units).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The phoenix flag is a process-wide global: serialize the tests that
    /// touch it.
    static PHOENIX_LOCK: Mutex<()> = Mutex::new(());

    fn fresh_threaded() -> ThreadedServer {
        ThreadedServer::from_config(&Config::default(), ())
    }

    fn fresh_gevent() -> GeventServer {
        GeventServer::from_config(&Config::default(), ())
    }

    #[test]
    fn default_ports_and_limits() {
        // the defaults `__init__` reads from tools/config.py
        let config = Config::default();
        assert_eq!(config.http_port, 8069);
        assert_eq!(config.gevent_port, 8072);
        assert_eq!(config.http_interface, "127.0.0.1");
        assert_eq!(config.max_cron_threads, 2);
        assert_eq!(config.limit_time_real, 120);
        assert_eq!(config.limit_time_real_cron, -1);
        assert_eq!(config.limit_time_worker_cron, 0);
        assert_eq!(config.limit_memory_soft, 2048 * 1024 * 1024);
        assert_eq!(config.limit_memory_soft_gevent, None);
    }

    #[test]
    fn threaded_server_from_config() {
        let config = Config {
            http_port: 9000,
            http_interface: "127.0.0.1".to_string(),
            ..Config::default()
        };
        let server = ThreadedServer::from_config(&config, ());
        assert_eq!(server.common.interface, "127.0.0.1");
        assert_eq!(server.common.port(), 9000);
        assert_eq!(server.common.pid, std::process::id());
        assert_eq!(server.common.logger.name, "odoo.service.server.ThreadedServer");
        // __init__ runtime fields
        assert_eq!(server.quit_signals_received.load(Ordering::SeqCst), 0);
        assert!(!server.running.load(Ordering::SeqCst));
        assert!(!server.stop_event.is_set());
        assert!(server.limits_reached_threads.lock().unwrap().is_empty());
        assert!(server.limit_reached_time.lock().unwrap().is_none());
        // main_thread_id: the calling thread, registered non-daemon
        let me = current_thread_ident();
        assert_eq!(server.main_thread_id, me);
        let me_meta = enumerate_threads()
            .into_iter()
            .find(|meta| meta.ident == me)
            .expect("main thread registered");
        assert!(!me_meta.daemon);
    }

    #[test]
    fn threaded_server_empty_interface_defaults_to_all_ones() {
        // config['http_interface'] or '0.0.0.0'
        let config = Config {
            http_interface: String::new(),
            ..Config::default()
        };
        let server = ThreadedServer::from_config(&config, ());
        assert_eq!(server.common.interface, "0.0.0.0");
    }

    #[test]
    fn port_options_parse_into_the_servers() {
        // the config parsing (`--http-port` / `--gevent-port`) the __init__s read
        let mut config = Config::default();
        assert!(config.set("http_port", "9000").unwrap());
        assert!(config.set("gevent_port", "9001").unwrap());
        let threaded = ThreadedServer::from_config(&config, ());
        let gevent = GeventServer::from_config(&config, ());
        assert_eq!(threaded.common.port(), 9000);
        assert_eq!(gevent.common.port(), 9001);
        assert_eq!(gevent.common.logger.name, "odoo.service.server.GeventServer");
        assert!(lock_ok(&gevent.httpd).is_none());
    }

    #[test]
    fn signal_int_then_term_is_a_forced_shutdown() {
        let server = fresh_threaded();
        // the first signal initiates the graceful shutdown
        assert_eq!(server.signal_handler(Signal::SigInt), SignalAction::Interrupt);
        assert_eq!(server.quit_signals_received.load(Ordering::SeqCst), 1);
        // a second one forces an immediate exit
        assert_eq!(server.signal_handler(Signal::SigTerm), SignalAction::Exit(0));
        assert_eq!(server.quit_signals_received.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn signal_hup_before_the_wait_loop() {
        let _guard = lock_ok(&PHOENIX_LOCK);
        set_server_phoenix(false);
        // SIGHUP during the startup section: the restart is armed but the
        // handler does not interrupt (it would escape run()).
        let server = fresh_threaded();
        assert_eq!(server.signal_handler(Signal::SigHup), SignalAction::Ignore);
        assert!(server_phoenix());
        assert_eq!(server.quit_signals_received.load(Ordering::SeqCst), 1);
        set_server_phoenix(false);
    }

    #[test]
    fn signal_hup_in_the_wait_loop_interrupts() {
        let _guard = lock_ok(&PHOENIX_LOCK);
        set_server_phoenix(false);
        let server = fresh_threaded();
        server.running.store(true, Ordering::SeqCst);
        assert_eq!(server.signal_handler(Signal::SigHup), SignalAction::Interrupt);
        assert!(server_phoenix());
        assert_eq!(server.quit_signals_received.load(Ordering::SeqCst), 1);
        // a duplicate SIGHUP while a shutdown/restart is pending is swallowed
        assert_eq!(server.signal_handler(Signal::SigHup), SignalAction::Ignore);
        assert_eq!(server.quit_signals_received.load(Ordering::SeqCst), 1);
        server.running.store(false, Ordering::SeqCst);
        set_server_phoenix(false);
    }

    #[test]
    fn signal_xcpu_and_chld() {
        let server = fresh_threaded();
        // SIGXCPU: immediate exit
        assert_eq!(server.signal_handler(Signal::SigXcpu), SignalAction::Exit(0));
        // SIGCHLD: registered by start() but does nothing
        assert_eq!(server.signal_handler(Signal::SigChld), SignalAction::None);
        assert_eq!(server.quit_signals_received.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn process_limit_memory_soft() {
        let config = Config::default();
        let server = fresh_threaded();
        let me = current_thread_ident();
        let soft = config.limit_memory_soft as u64;
        // over the soft limit: the current thread is flagged
        server.process_limit_with(&config, soft + 1024, &[], time_now(), &|_| true);
        assert!(lock_ok(&server.limits_reached_threads).contains(&me));
        assert!(lock_ok(&server.limit_reached_time).is_some());
        // under it: nothing is flagged
        let server = fresh_threaded();
        server.process_limit_with(&config, soft - 1024, &[], time_now(), &|_| true);
        assert!(!lock_ok(&server.limits_reached_threads).contains(&me));
        assert!(lock_ok(&server.limit_reached_time).is_none());
        // a disabled limit (0) never triggers
        let config = Config {
            limit_memory_soft: 0,
            ..Config::default()
        };
        let server = fresh_threaded();
        server.process_limit_with(&config, u64::MAX, &[], time_now(), &|_| true);
        assert!(lock_ok(&server.limits_reached_threads).is_empty());
    }

    fn thread_meta(ident: u64, daemon: bool, type_: ThreadType, start_time: Option<f64>) -> ThreadMeta {
        ThreadMeta {
            ident,
            name: format!("thread{ident}"),
            daemon,
            type_,
            start_time,
            processing_http: false,
        }
    }

    #[test]
    fn process_limit_time_real() {
        let config = Config::default();
        // defaults: limit_time_real = 120, limit_time_real_cron = -1
        let now = 10_000.0;
        let threads = [
            // cron: limit_time_real_cron < 0 → limit_time_real (120) < 200
            thread_meta(1, true, ThreadType::Cron, Some(now - 200.0)),
            // non-daemon http over the limit
            thread_meta(2, false, ThreadType::Http, Some(now - 200.0)),
            // websocket requests excluded
            thread_meta(3, false, ThreadType::Websocket, Some(now - 200.0)),
            // daemon http excluded
            thread_meta(4, true, ThreadType::Http, Some(now - 200.0)),
            // no start_time: not checked
            thread_meta(5, true, ThreadType::Cron, None),
            // young enough
            thread_meta(6, false, ThreadType::Http, Some(now - 10.0)),
        ];
        let server = fresh_threaded();
        server.process_limit_with(&config, 0, &threads, now, &|_| true);
        let limits = lock_ok(&server.limits_reached_threads);
        assert!(limits.contains(&1));
        assert!(limits.contains(&2));
        assert!(!limits.contains(&3));
        assert!(!limits.contains(&4));
        assert!(!limits.contains(&5));
        assert!(!limits.contains(&6));
        assert!(lock_ok(&server.limit_reached_time).is_some());
    }

    #[test]
    fn process_limit_cron_uses_limit_time_real_cron_when_positive() {
        // config['limit_time_real_cron'] >= 0 overrides limit_time_real for cron
        let config = Config {
            limit_time_real: 500,
            limit_time_real_cron: 10,
            ..Config::default()
        };
        let now = 10_000.0;
        let threads = [
            thread_meta(1, true, ThreadType::Cron, Some(now - 200.0)), // over 10s
            thread_meta(2, false, ThreadType::Http, Some(now - 200.0)), // under 500s
        ];
        let server = fresh_threaded();
        server.process_limit_with(&config, 0, &threads, now, &|_| true);
        let limits = lock_ok(&server.limits_reached_threads);
        assert!(limits.contains(&1));
        assert!(!limits.contains(&2));
    }

    #[test]
    fn process_limit_drops_dead_threads_and_resets() {
        let config = Config::default();
        let now = 10_000.0;
        let threads = [
            thread_meta(1, false, ThreadType::Http, Some(now - 200.0)),
            thread_meta(2, false, ThreadType::Http, Some(now - 200.0)),
        ];
        let server = fresh_threaded();
        // thread 2 finished before the server could restart
        server.process_limit_with(&config, 0, &threads, now, &|ident| ident == 1);
        {
            let limits = lock_ok(&server.limits_reached_threads);
            assert!(limits.contains(&1));
            assert!(!limits.contains(&2));
        }
        assert!(lock_ok(&server.limit_reached_time).is_some());
        // when every flagged thread is dead again, the limit time resets
        server.process_limit_with(&config, 0, &[], now, &|_| false);
        assert!(lock_ok(&server.limits_reached_threads).is_empty());
        assert!(lock_ok(&server.limit_reached_time).is_none());
    }

    #[test]
    fn process_limit_keeps_the_first_reached_time() {
        // limit_reached_time = limit_reached_time or time.time()
        let config = Config::default();
        let server = fresh_threaded();
        server.process_limit_with(&config, 0, &[thread_meta(1, false, ThreadType::Http, Some(0.0))], 10_000.0, &|_| true);
        assert_eq!(lock_ok(&server.limit_reached_time).as_ref(), Some(&10_000.0));
        server.process_limit_with(&config, 0, &[thread_meta(1, false, ThreadType::Http, Some(0.0))], 10_100.0, &|_| true);
        assert_eq!(lock_ok(&server.limit_reached_time).as_ref(), Some(&10_000.0));
    }

    #[test]
    fn cron_databases_check_all_beat() {
        let all = OrderedSet::new(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        let notified = OrderedSet::new(vec!["c".to_string(), "x".to_string()]);
        // process notified databases first, then the other ones; unknown
        // notified databases are dropped
        assert_eq!(
            cron_databases_this_beat(&notified, &all, true),
            Some(vec!["c".to_string(), "a".to_string(), "b".to_string()])
        );
        // restrict to notified databases only; none known → the loop continues
        assert_eq!(
            cron_databases_this_beat(&notified, &all, false),
            Some(vec!["c".to_string()])
        );
        let unknown = OrderedSet::new(vec!["x".to_string()]);
        assert_eq!(cron_databases_this_beat(&unknown, &all, false), None);
        assert_eq!(
            cron_databases_this_beat(&unknown, &all, true),
            Some(vec!["a".to_string(), "b".to_string(), "c".to_string()])
        );
    }

    #[test]
    fn check_all_due_first_beat_and_interval() {
        // check_all_time initialized far in the past (0.0): the first beat
        // checks all the databases
        assert!(check_all_due(0.0, 1.7e9));
        // checked less than one SLEEP_INTERVAL ago: not due
        assert!(!check_all_due(1.7e9 - 30.0, 1.7e9));
        // more than one SLEEP_INTERVAL ago: due again
        assert!(check_all_due(1.7e9 - 61.0, 1.7e9));
    }

    #[test]
    fn cron_thread_names_match_max_cron_threads() {
        // default max_cron_threads = 2
        assert_eq!(
            cron_thread_names(),
            vec![
                "odoo.service.cron.cron0".to_string(),
                "odoo.service.cron.cron1".to_string()
            ]
        );
        let number = number_of("odoo.service.cron.cron1");
        assert_eq!(number, 1);
    }

    #[test]
    fn bind_addresses() {
        assert_eq!(bind_address("127.0.0.1", 8069).unwrap().to_string(), "127.0.0.1:8069");
        // '::' is the dual-stack unspecified address
        assert_eq!(bind_address("::", 8069).unwrap().to_string(), "[::]:8069");
        assert_eq!(bind_address("::1", 8072).unwrap().to_string(), "[::1]:8072");
        assert!(bind_address("300.1.2.3", 8069).is_err());
    }

    #[test]
    fn http_spawn_condition() {
        // defaults: http_enable = true, test_enable = false
        assert!(http_spawn_requested(false));
        assert!(!http_spawn_requested(true));
    }

    #[test]
    fn stop_event_set_and_is_set() {
        let event = StopEvent::new();
        assert!(!event.is_set());
        event.set();
        assert!(event.is_set());
    }

    #[test]
    fn on_stop_functions_run_and_survive_panics() {
        let server = fresh_threaded();
        static CALLS: AtomicU64 = AtomicU64::new(0);
        on_stop(|| {
            CALLS.fetch_add(1, Ordering::SeqCst);
        });
        // except Exception: warning("Exception in %s", ...)
        on_stop(|| panic!("cleanup boom"));
        server.common.stop();
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        // the list is never cleared: a second stop runs them again
        server.common.stop();
        assert_eq!(CALLS.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn gevent_server_from_config() {
        let config = Config {
            gevent_port: 9001,
            http_port: 9000,
            ..Config::default()
        };
        let server = GeventServer::from_config(&config, ());
        // self.port = config['gevent_port'] (not the http port)
        assert_eq!(server.common.port(), 9001);
        assert_eq!(server.common.logger.name, "odoo.service.server.GeventServer");
        assert_eq!(server.common.pid, std::process::id());
        assert!(lock_ok(&server.httpd).is_none());
        // sigint_handler without an httpd is a no-op
        assert_eq!(server.sigint_handler(Signal::SigInt), SignalAction::None);
    }

    #[test]
    fn gevent_sigint_handler_stops_the_httpd() {
        let server = fresh_gevent();
        *lock_ok(&server.httpd) = Some(GeventHttpd {
            stop_event: StopEvent::new(),
        });
        let httpd = lock_ok(&server.httpd).as_ref().unwrap().clone();
        assert!(!httpd.stop_event.is_set());
        assert_eq!(server.sigint_handler(Signal::SigInt), SignalAction::None);
        assert!(httpd.stop_event.is_set());
    }

    #[test]
    fn gevent_process_limits() {
        let config = Config::default();
        let server = fresh_gevent();
        let soft = config.limit_memory_soft as u64;
        // everything fine
        assert!(!server.process_limits_with(&config, Some(100), 100, soft - 1));
        // the parent changed
        assert!(server.process_limits_with(&config, Some(100), 101, 0));
        // memory over the soft limit
        assert!(server.process_limits_with(&config, Some(100), 100, soft + 1));
        // limit_memory_soft_gevent wins when set (and 0 falls back, like `or`)
        let config = Config {
            limit_memory_soft: 10_000,
            limit_memory_soft_gevent: Some(5_000),
            ..Config::default()
        };
        let server = fresh_gevent();
        assert!(server.process_limits_with(&config, Some(1), 1, 6_000));
        assert!(!server.process_limits_with(&config, Some(1), 1, 4_000));
        let config = Config {
            limit_memory_soft: 10_000,
            limit_memory_soft_gevent: Some(0),
            ..Config::default()
        };
        let server = fresh_gevent();
        assert!(server.process_limits_with(&config, Some(1), 1, 11_000));
        assert!(!server.process_limits_with(&config, Some(1), 1, 9_000));
    }

    #[test]
    fn gevent_stop_without_httpd_runs_the_on_stop_functions() {
        let server = fresh_gevent();
        static CALLS: AtomicU64 = AtomicU64::new(0);
        on_stop(|| {
            CALLS.fetch_add(1, Ordering::SeqCst);
        });
        // super().stop() — the on-stop functions
        futures::executor::block_on(server.stop()).unwrap();
        assert!(CALLS.load(Ordering::SeqCst) >= 1);
    }

    #[test]
    fn thread_registry_lifecycle() {
        // register / set / drop, like the attributes the Python source sets
        let ident = register_thread("worker", false, ThreadType::Http);
        assert!(thread_is_alive(ident));
        set_thread_start_time(ident, Some(1.0));
        set_thread_processing_http(ident, true);
        let meta = enumerate_threads()
            .into_iter()
            .find(|meta| meta.ident == ident)
            .expect("registered thread enumerated");
        assert_eq!(meta.name, "worker");
        assert!(!meta.daemon);
        assert_eq!(meta.type_, ThreadType::Http);
        assert_eq!(meta.start_time, Some(1.0));
        assert!(meta.processing_http);
        drop_thread(ident);
        assert!(!thread_is_alive(ident));
        assert!(!enumerate_threads().iter().any(|meta| meta.ident == ident));
    }

    #[test]
    fn common_server_fields_defaults() {
        let config = Config::default();
        let fields = CommonServerFields::from_config(&config, "ThreadedServer", ());
        assert_eq!(fields.logger.name, "odoo.service.server.ThreadedServer");
        assert_eq!(fields.pid, std::process::id());
        // close_socket (the CommonServer method) is exercised in integration:
        // it needs a real socket and this unit tests no port bindings.
        let _ = fields;
    }
}
