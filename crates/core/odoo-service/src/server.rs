//! Port of `odoo/service/server.py` (unit: service-server): the wakeup-pipe
//! helpers, the `CommonServer` base class, the `PreforkServer` (aka
//! Multicorn), the file-system watchers for autoreload and the
//! `start`/`stop` public API.
//!
//! Lines 259–770 (`ThreadedServer`, `GeventServer`) are ported by unit
//! service-threaded (`crate::server_threaded`); the `Worker` classes
//! (lines 1148–1411) belong to that unit as well and are referenced from
//! [`prefork`] through a documented stand-in.
//!
//! Python picks the server class with
//! `Server = ThreadedServer or GeventServer or PreforkServer` (gevent when
//! `odoo.evented`, prefork when `config['workers']`, threaded otherwise) and
//! assigns `Server` at the end of the file. The port has no gevent (tokio),
//! and the threaded mode is served by the axum server of `odoo-http`
//! (docs/HTTP_DESIGN.md §9, units service-threaded / http-server), so
//! [`Server`] is always [`PreforkServer`].

#[path = "server/heartbeat.rs"]
pub mod heartbeat;
#[path = "server/prefork.rs"]
pub mod prefork;
#[path = "server/watchdog.rs"]
pub mod watchdog;

pub use prefork::{PreforkServer, WorkerClass, WorkerHandle};
pub use watchdog::{FSWatcherBase, FSWatcherInotify, FSWatcherWatchdog, WatchdogEvent, WatchdogEventKind};

use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;

use odoo::config::{self, Config};
use odoo::prelude::*;
use odoo_tools::misc::stripped_sys_argv_from;

/// `SLEEP_INTERVAL = 60     # 1 min` (the idle sleep of the cron workers).
pub const SLEEP_INTERVAL: f64 = 60.0;

/// `GEVENT_STOP_TIMEOUT = 60` (used by the GeventServer, unit
/// service-threaded).
pub const GEVENT_STOP_TIMEOUT: f64 = 60.0;

/// `_RELOAD_EXIT_CODE = 75  # EX_TEMPFAIL from sysexits.h: child asks
/// supervisor to respawn`.
pub const _RELOAD_EXIT_CODE: i32 = 75;

/// The signals the prefork server handles (`signal.SIGINT`, `SIGTERM`,
/// `SIGHUP`, `SIGCHLD`, `SIGQUIT`, `SIGUSR1`, `SIGUSR2`, `SIGTTIN`,
/// `SIGTTOU` and `SIGKILL` of the Python source).
///
/// The variants exist on every platform — only their mapping from OS signals
/// is platform specific ([`PreforkServer::start`]: every signal on unix,
/// Ctrl-C / Ctrl-Close on Windows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// `signal.SIGINT`.
    SigInt,
    /// `signal.SIGTERM`.
    SigTerm,
    /// `signal.SIGHUP` (restart on kill -HUP).
    SigHup,
    /// `signal.SIGCHLD`.
    SigChld,
    /// `signal.SIGQUIT` (dump stacks on kill -3).
    SigQuit,
    /// `signal.SIGUSR1`.
    SigUsr1,
    /// `signal.SIGUSR2`.
    SigUsr2,
    /// `signal.SIGTTIN` (increase number of workers).
    SigTtin,
    /// `signal.SIGTTOU` (decrease number of workers).
    SigTtou,
    /// `signal.SIGKILL`.
    SigKill,
}

impl std::fmt::Display for Signal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Signal::SigInt => "SIGINT",
            Signal::SigTerm => "SIGTERM",
            Signal::SigHup => "SIGHUP",
            Signal::SigChld => "SIGCHLD",
            Signal::SigQuit => "SIGQUIT",
            Signal::SigUsr1 => "SIGUSR1",
            Signal::SigUsr2 => "SIGUSR2",
            Signal::SigTtin => "SIGTTIN",
            Signal::SigTtou => "SIGTTOU",
            Signal::SigKill => "SIGKILL",
        };
        f.write_str(name)
    }
}

/// The `KeyboardInterrupt` of the Python source: `process_signals` raises it
/// on SIGINT/SIGTERM (and on SIGHUP, after setting `server_phoenix`) to stop
/// the main loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StopSignal;

// -----------------------------------------------------------
// `set_limit_memory_hard` and the self-pipe helpers (the lines
// 72–114 of the Python source)
// -----------------------------------------------------------

/// `set_limit_memory_hard()`: cap the address space of the current process
/// (`resource.setrlimit(resource.RLIMIT_AS, ...)`) on Linux.
pub fn set_limit_memory_hard() {
    // if platform.system() != 'Linux': return
    if !cfg!(target_os = "linux") {
        return;
    }
    let config = config::config();
    // import odoo; if odoo.evented and config['limit_memory_hard_gevent']:
    //     limit_memory_hard = config['limit_memory_hard_gevent']
    // `odoo.evented` is always False in the port (gevent is dropped), so the
    // gevent override never applies.
    let Some(limit_memory_hard) =
        limit_memory_hard_value(false, config.limit_memory_hard, config.limit_memory_hard_gevent)
    else {
        return;
    };
    #[cfg(not(target_os = "linux"))]
    let _ = limit_memory_hard;
    #[cfg(target_os = "linux")]
    {
        // rlimit = resource.RLIMIT_AS
        // _soft, hard = resource.getrlimit(rlimit)
        // resource.setrlimit(rlimit, (limit_memory_hard, hard))
        let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut limit) } != 0 {
            let error = std::io::Error::last_os_error();
            log::warn!("getrlimit(RLIMIT_AS) failed: {error}");
            return;
        }
        limit.rlim_cur = limit_memory_hard as libc::rlim_t;
        if unsafe { libc::setrlimit(libc::RLIMIT_AS, &limit) } != 0 {
            let error = std::io::Error::last_os_error();
            log::warn!("setrlimit(RLIMIT_AS, {}) failed: {error}", limit_memory_hard);
        }
    }
}

/// The `limit_memory_hard` value that applies (`set_limit_memory_hard`'s
/// selection): `limit_memory_hard_gevent` only in evented (gevent) mode and
/// only when it is set; `None` when nothing applies (Python `0`/`False`).
pub fn limit_memory_hard_value(
    evented: bool,
    limit_memory_hard: i64,
    limit_memory_hard_gevent: Option<i64>,
) -> Option<i64> {
    let mut limit = limit_memory_hard;
    if evented && limit_memory_hard_gevent.is_some_and(|value| value != 0) {
        limit = limit_memory_hard_gevent.expect("checked above");
    }
    // if limit_memory_hard:
    if limit != 0 { Some(limit) } else { None }
}

/// The capacity of a signal pipe: the `os.pipe()` of the Python source
/// buffers 64KiB before a write would block (Python catches
/// `BlockingIOError` and drops the ping).
const PIPE_CAPACITY: usize = 65536;

/// `os.getppid()` (server.py:1197, server.py:664): libc on unix; std has no
/// parent-pid API and `windows-sys` is not a dependency of the crate, so the
/// Windows build keeps the gap (the prefork server of the Python source is
/// posix-only anyway).
pub(crate) fn os_getppid() -> u32 {
    #[cfg(unix)]
    {
        unsafe { libc::getppid() }
    }
    #[cfg(not(unix))]
    {
        todo!("TODO(port): service/server.py:1197 os.getppid(): no parent-pid API in std \
               (windows-sys not a dependency)")
    }
}

/// `memory_info(psutil.Process(...))` (server.py:311, 667, 1205): Python's
/// `osutil.memory_info` returns `memory_info().vms` (the rss on macOS,
/// osutil.py:79-87). The port reads the same `/proc/self/statm` field psutil
/// does (Linux); the other platforms keep the gap. A failed read gives `0`
/// (no limit triggered) where psutil would raise.
pub(crate) fn current_process_memory() -> u64 {
    #[cfg(target_os = "linux")]
    {
        // /proc/self/statm: "size resident shared text lib data dt" in pages;
        // `size` is the vms psutil reports
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(0) as u64;
        match std::fs::read_to_string("/proc/self/statm") {
            Ok(statm) => statm
                .split_whitespace()
                .next()
                .and_then(|pages| pages.parse::<u64>().ok())
                .map(|pages| pages.saturating_mul(page_size))
                .unwrap_or(0),
            Err(_) => 0,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        todo!("TODO(port): service/server.py:1205 memory_info(psutil.Process(os.getpid())): needs \
               a process-metrics crate (sysinfo / windows-sys) on this platform")
    }
}

/// `pipe_new()`: a non-blocking wakeup pipe.
///
/// Python returns an `(read, write)` pair of `os.pipe()` fds marked
/// `O_NONBLOCK` and `FD_CLOEXEC`. The port has no fds here (and no `fork` to
/// inherit them): the pipe is a pending-ping counter plus a `Notify` — the
/// signal handlers ping it ([`pipe_ping`]) and the server loop awaits it
/// ([`PreforkServer::sleep`]). The handle is process-local: nothing to mark
/// close-on-exec, and spawned processes never see it.
pub struct SignalPipe {
    /// The pending pings (the `.` bytes written into the pipe).
    pending: std::sync::atomic::AtomicUsize,
    /// Wakes the sleeping server (`select()` on the read end).
    notify: Notify,
}

impl SignalPipe {
    fn new() -> SignalPipe {
        SignalPipe {
            pending: std::sync::atomic::AtomicUsize::new(0),
            notify: Notify::new(),
        }
    }

    /// Whether a ping is pending (the read end would be `select()`-ready).
    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::SeqCst) > 0
    }

    /// `select()` on the read end: wait until a ping arrives.
    pub async fn wait(&self) {
        self.notify.notified().await;
    }

    /// Drain the pending pings (the read side of [`empty_pipe`]).
    pub fn drain(&self) {
        self.pending.store(0, Ordering::SeqCst);
    }
}

/// `pipe_new()`: build a new signal pipe.
pub fn pipe_new() -> SignalPipe {
    SignalPipe::new()
}

/// `pipe_ping(pipe)`: write a `.` into the pipe; the write is dropped when
/// the pipe is full (Python catches `BlockingIOError`).
pub fn pipe_ping(pipe: &SignalPipe) {
    loop {
        let pending = pipe.pending.load(Ordering::SeqCst);
        if pending >= PIPE_CAPACITY {
            // except BlockingIOError: pass
            return;
        }
        if pipe
            .pending
            .compare_exchange_weak(pending, pending + 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            pipe.notify.notify_one();
            return;
        }
    }
}

/// `empty_pipe(fd)`: read the pipe until it is empty (Python catches
/// `BlockingIOError` on the non-blocking fd).
pub fn empty_pipe(pipe: &SignalPipe) {
    pipe.drain();
}

/// `cron_database_list()`: the databases to poll for cron jobs
/// (`config['db_name'] or list_dbs(force=True)`). `list_dbs` touches the
/// database, so the port makes the whole helper async (PORTING_GUIDE §11;
/// Python's is sync over the blocking psycopg2 cursor).
pub async fn cron_database_list() -> OdooResult<Vec<String>> {
    cron_database_list_with(
        config::config().db_name.clone(),
        || Box::pin(odoo_modules::db::list_dbs(true)),
    )
    .await
}

/// [`cron_database_list`] on an explicit `db_name` and `list_dbs` (the pure
/// part, testable; `list_dbs` belongs to unit modules-db). The injected
/// closure returns its future boxed (`BoxFuture`), so both the real
/// `list_dbs` and the tests can pass one.
pub async fn cron_database_list_with<F, Fut>(
    db_name: Option<Vec<String>>,
    list_dbs: F,
) -> OdooResult<Vec<String>>
where
    F: Fn() -> Fut,
    Fut: Future<Output = OdooResult<Vec<String>>> + Send,
{
    // config['db_name'] or list_dbs(force=True)
    match db_name {
        Some(names) if !names.is_empty() => Ok(names),
        _ => list_dbs().await,
    }
}

// ----------------------------------------------------------
// `CommonServer` (the lines 212–256 of the Python source)
// ----------------------------------------------------------

/// The WSGI application served by the server (`odoo.http.router.root`).
pub type App = Arc<odoo_http::router::Application>;

/// `CommonServer`: the fields and helpers shared by every server class.
pub struct CommonServer {
    /// `self.app`: the application served by this server.
    pub app: App,
    // config
    /// `config['http_interface'] or '0.0.0.0'`.
    pub interface: String,
    /// `config['http_port']`.
    pub port: i64,
    // runtime
    /// `os.getpid()`.
    pub pid: u32,
}

/// `_on_stop_funcs`: the callbacks registered with
/// [`CommonServer::on_stop`] (a class attribute of the Python source).
static ON_STOP_FUNCS: Mutex<Vec<Box<dyn Fn() + Send>>> = Mutex::new(Vec::new());

impl CommonServer {
    /// `CommonServer(app)` on the global configuration.
    pub fn new(app: App) -> CommonServer {
        CommonServer::new_with_config(app, &config::config())
    }

    /// [`CommonServer::new`] on an explicit configuration (the tests).
    pub fn new_with_config(app: App, config: &Config) -> CommonServer {
        CommonServer {
            app,
            // config['http_interface'] or '0.0.0.0'
            interface: if config.http_interface.is_empty() {
                "0.0.0.0".to_string()
            } else {
                config.http_interface.clone()
            },
            port: config.http_port,
            pid: std::process::id(),
        }
    }

    /// `close_socket(sock)`: close a socket instance cleanly.
    ///
    /// The port's sockets close on drop and a listening socket cannot be shut
    /// down through the std/tokio API (`SHUT_RDWR` needs a socket crate), so
    /// the body stays pending; the EBADF/ENOTCONN errno dance of the Python
    /// source has no counterpart here.
    pub fn close_socket(_sock: &std::net::TcpStream) {
        todo!("TODO(port): service/server.py:229 sock.shutdown(SHUT_RDWR) + close: no \
               shutdown API for a listener in std/tokio (sockets close on drop)");
    }

    /// `on_stop(func)`: Register a cleanup function to be executed when the
    /// server stops.
    pub fn on_stop(func: Box<dyn Fn() + Send>) {
        ON_STOP_FUNCS.lock().expect("on_stop funcs lock").push(func);
    }

    /// `stop()`: run the callbacks registered with [`CommonServer::on_stop`].
    pub fn stop(&self) {
        let funcs = std::mem::take(&mut *ON_STOP_FUNCS.lock().expect("on_stop funcs lock"));
        for func in funcs.iter() {
            // try: func() except Exception: warning
            let func: &dyn Fn() = func.as_ref();
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| func())).is_err() {
                log::warn!(target: "odoo.service.server.CommonServer", "Exception in on_stop callback");
            }
        }
        // the Python source keeps `_on_stop_funcs` as-is: restore the
        // callbacks, so that stopping twice runs them twice
        ON_STOP_FUNCS.lock().expect("on_stop funcs lock").extend(funcs);
    }
}

// ----------------------------------------------------------
// start/stop public api (the lines 1414–1632 of the Python source)
// ----------------------------------------------------------

/// `server`: the running server, installed by [`start`] (`None` before).
static SERVER: tokio::sync::Mutex<Option<PreforkServer>> = tokio::sync::Mutex::const_new(None);

/// `server`: the running server (`server = PreforkServer(root)` of the
/// Python source; `None` before [`start`]).
pub async fn server() -> tokio::sync::MutexGuard<'static, Option<PreforkServer>> {
    SERVER.lock().await
}

/// `server_phoenix`: set when a reload was requested (`kill -HUP`); the
/// server re-executes itself at the end of [`start`].
static SERVER_PHOENIX: AtomicBool = AtomicBool::new(false);

/// `server_phoenix` (the module global).
pub fn server_phoenix() -> bool {
    SERVER_PHOENIX.load(Ordering::SeqCst)
}

/// `server_phoenix = ...` (the module global; the SIGHUP arm of
/// `PreforkServer::process_signals` sets it, `PreforkServer::stop` clears it).
pub fn set_server_phoenix(value: bool) {
    SERVER_PHOENIX.store(value, Ordering::SeqCst);
}

/// `load_openerp_module(m)` (`modules/module.py`): the import of an addon
/// module.
fn load_openerp_module(module: &str) -> OdooResult<()> {
    odoo_modules::module::load_openerp_module(module)
}

/// `load_server_wide_modules()`: load the modules of
/// `config['server_wide_modules']`.
pub fn load_server_wide_modules() {
    // with gc.disabling_gc(): Dropped — the port has no garbage collector.
    for m in &config::config().server_wide_modules {
        // try: load_openerp_module(m)
        match load_openerp_module(m) {
            Ok(()) => {}
            Err(exc) => {
                let mut msg = String::new();
                if m == "web" {
                    msg = "\n    The `web` module is provided by the addons found in the `openerp-web` project.\n    Maybe you forgot to add those addons in your addons_path configuration.".to_string();
                }
                // _logger.exception(...): the error itself stands in for the
                // traceback (no exception machinery in the log crate)
                log::error!("Failed to load server-wide module `{}`.{} {}", m, msg, exc);
            }
        }
    }
}

/// `_reexec(updated_modules)`: reexecute the server process with (nearly)
/// the same arguments.
///
/// Python replaces the process image with `os.execve(sys.executable, args,
/// os.environ)`; a Rust process cannot do that, so the port spawns a fresh
/// copy of the server binary with the same arguments and stops the current
/// one (`std::process::exit`). The environment is inherited, which keeps the
/// `LISTEN_*` variables for socket activation across the re-exec.
pub fn _reexec(updated_modules: &[String]) -> OdooResult<()> {
    // if osutil.is_running_as_nt_service(): net stop/start (the Windows
    // service of the Python source; the helper of odoo-tools is itself
    // pending on this platform)
    if odoo_tools::osutil::is_running_as_nt_service() {
        #[cfg(windows)]
        {
            let service = format!(
                "net stop {} && net start {}",
                odoo::release::NT_SERVICE_NAME,
                odoo::release::NT_SERVICE_NAME
            );
            let _ = std::process::Command::new("cmd").arg("/C").arg(&service).status();
        }
    }
    let exe = std::env::current_exe()?;
    let argv: Vec<String> = std::env::args().collect();
    let args = reexec_args(Some(updated_modules), &argv, &exe)?;

    // The DEBUGPY_RUNNING supervisor/subprocess design is a feature of the
    // python debugger (debugpy): Dropped.

    // posix: execve resets caught signal handlers to their default
    // disposition, so a SIGHUP that lands before the re-exec'd process
    // reinstalls its handler would kill it — the Python source sets SIGHUP to
    // SIG_IGN across the exec. The port's child is spawned (not exec'd) but
    // inherits the ignored disposition across the spawn the same way.
    #[cfg(unix)]
    {
        // signal.signal(SIGHUP, SIG_IGN): the spawned child inherits the
        // ignored disposition, like execve keeps it; the new server re-arms
        // its own handler when it installs the tokio hangup stream. This
        // process exits right below, its own handler does not matter anymore.
        unsafe {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
        }
        match std::process::Command::new(&exe).args(&args).spawn() {
            Ok(_child) => std::process::exit(0),
            Err(exc) => Err(OdooError::internal(format!("reexec {exe:?} {args:?}: {exc}"))),
        }
    }
    // os.execve(sys.executable, args, os.environ): spawn + exit (see the
    // deviation note above)
    #[cfg(not(unix))]
    {
        match std::process::Command::new(&exe).args(&args).spawn() {
            Ok(_child) => std::process::exit(0),
            Err(exc) => Err(OdooError::internal(format!("reexec {exe:?} {args:?}: {exc}"))),
        }
    }
}

/// The command line of the re-executed server (`_reexec`), computed on an
/// explicit argv and binary path so the rule is testable: the stripped
/// `sys.argv`, `-u <modules>` appended, and the server binary prepended when
/// the first argument is not already the program.
pub fn reexec_args(
    updated_modules: Option<&[String]>,
    argv: &[String],
    exe: &Path,
) -> OdooResult<Vec<String>> {
    let exe_string = exe.to_string_lossy().to_string();
    let exe_name = exe.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    // args = stripped_sys_argv()
    let mut args = stripped_sys_argv_from(&[], argv)?;
    // if updated_modules: args += ["-u", ','.join(updated_modules)]
    if let Some(updated_modules) = updated_modules.filter(|modules| !modules.is_empty()) {
        args.push("-u".to_string());
        args.push(updated_modules.join(","));
    }
    // if not args or args[0] not in (sys.executable, exe): args.insert(0, sys.executable)
    if args
        .first()
        .map(|first| first.as_str() != exe_string && first.as_str() != exe_name)
        .unwrap_or(true)
    {
        args.insert(0, exe_string);
    }
    Ok(args)
}

/// The `config['test_enable']` tail of the preload loop — run the
/// post-install tests (`odoo.tests.loader`, unit tests) and read
/// `registry._assertion_report` (not modelled by the odoo-orm shim, unit
/// orm-registry). Returns whether the assertion report failed (`rc += 1`).
async fn test_report_failed(
    _registry: &odoo_orm::registry::Registry,
    _update_module: bool,
) -> OdooResult<bool> {
    todo!("TODO(port): service/server.py:1528 the config['test_enable'] post-install suite \
           (odoo.tests loader, unit tests) and registry._assertion_report (unit orm-registry)")
}

/// `Registry.registries.count` when nothing shrank it: the "random default
/// value" 42 of `LRU[str, Registry](42)` (orm/registry.py:96). The odoo-orm
/// shim exposes no getter for the live count.
const DEFAULT_REGISTRIES_COUNT: usize = 42;

/// `Registry.registries.count = registries_size`: the odoo-orm shim exposes
/// no setter for the LRU count yet.
fn set_registries_count(_registries_size: usize) {
    todo!("TODO(port): service/server.py:1508 Registry.registries.count = ...: no setter for \
           the LRU count in the odoo-orm shim (unit orm-registry)")
}

/// The `registries_size` computation of `preload_registries` (the LRU count
/// of `Registry.registries`), with the environment, the live count and the
/// platform injectable so the rule is testable.
pub fn registries_lru_size(
    getenv: &dyn Fn(&str) -> Option<String>,
    dbnames_count: usize,
    registries_count: usize,
    is_posix: bool,
    limit_memory_soft: i64,
) -> OdooResult<usize> {
    // registries_size = int(os.environ.get('ODOO_REGISTRY_LRU_SIZE') or 0)
    let mut registries_size: i64 = match getenv("ODOO_REGISTRY_LRU_SIZE") {
        None => 0,
        Some(value) if value.trim().is_empty() => 0,
        Some(value) => value.trim().parse::<i64>().map_err(|_| {
            OdooError::internal(format!("invalid literal for int() with base 10: {value:?}"))
        })?,
    };
    if registries_size == 0 && is_posix {
        // Size the LRU depending of the memory limits: a registry takes 10MB
        // of memory on average, so we reserve 10Mb (registry) + 5Mb (working
        // memory) per registry
        let avgsz: i64 = 15 * 1024 * 1024;
        let limit = if limit_memory_soft > 0 { limit_memory_soft } else { 2048 * 1024 * 1024 };
        // (limit_memory_soft // avgsz) or 1
        registries_size = if limit / avgsz == 0 { 1 } else { limit / avgsz };
    } else if registries_size == 0 && dbnames_count > registries_count {
        // If we give a list of databases higher and did not specify the size,
        // use the number of preloaded databases as the limit.
        registries_size = dbnames_count as i64;
    }
    Ok(usize::try_from(registries_size.max(0)).unwrap_or(0))
}

/// `preload_registries(dbnames)`: Preload a registries, possibly run a test
/// file. Returns the number of failed assertion reports (`-1` when a database
/// could not be initialized).
pub async fn preload_registries(dbnames: &[String]) -> OdooResult<i32> {
    // dbnames = dbnames or []
    let dbnames = dbnames.to_vec();
    let mut rc = 0;

    // preload_profiler = contextlib.nullcontext(); when ODOO_PROFILE_PRELOAD
    // is set the Python source wraps the loop in
    // profiler.Profiler(db=dbname, collectors=collectors) — the profiler of
    // odoo-tools is itself pending (profiler.rs:559), so the preload runs
    // unprofiled (the nullcontext default) until it lands.
    if std::env::var("ODOO_PROFILE_PRELOAD").is_ok() {
        todo!("TODO(port): service/server.py:1514 uses profiler.Profiler(db, collectors) \
               around the preload loop (unit tools-g)");
    }

    let config = config::config();
    let registries_size = registries_lru_size(
        &|name| std::env::var(name).ok(),
        dbnames.len(),
        DEFAULT_REGISTRIES_COUNT,
        cfg!(unix),
        config.limit_memory_soft,
    )?;
    if registries_size > 0 {
        // if registries_size: Registry.registries.count = registries_size
        set_registries_count(registries_size);
    }

    // if registry_idle_timeout := os.environ.get("ODOO_REGISTRY_MAX_IDLE_TIMEOUT"):
    //     Registry.idle_timeout = int(registry_idle_timeout)
    if let Some(timeout) = std::env::var("ODOO_REGISTRY_MAX_IDLE_TIMEOUT")
        .ok()
        .filter(|value| !value.is_empty())
    {
        let secs: i64 = timeout.trim().parse().map_err(|_| {
            OdooError::internal(format!("invalid literal for int() with base 10: {timeout:?}"))
        })?;
        // the drop-idle mechanism of the registry treats <= 0 as disabled
        *odoo_orm::registry::IDLE_TIMEOUT.lock().expect("idle timeout lock") =
            Duration::from_secs(secs.max(0) as u64);
    }

    for dbname in &dbnames {
        // threading.current_thread().dbname = dbname
        let outcome = odoo::logging::with_dbname(dbname, async {
            let config = config::config();
            // update_module = config['init'] or config['update'] or config['reinit']
            let update_module =
                !config.init.is_empty() || !config.update.is_empty() || !config.reinit.is_empty();
            // Registry.new(dbname, update_module=..., install_modules=config['init'],
            //              upgrade_modules=config['update'], reinit_modules=config['reinit'])
            // — the Rust `Registry::new` has no `update_module` parameter: the
            // loader derives it from the module lists.
            let registry = odoo_orm::registry::Registry::new(
                dbname.to_string(),
                config.init.clone(),
                config.update.clone(),
                config.reinit.clone(),
                None,
                15,
            )?;
            // run post-install tests + the assertion report check
            test_report_failed(&registry, update_module).await
        })
        .await;
        match outcome {
            Ok(failed) => {
                if failed {
                    rc += 1;
                }
            }
            // except Exception: _logger.critical('Failed to initialize database `%s`.')
            Err(exc) => {
                log::error!("Failed to initialize database `{}`. {}", dbname, exc);
                return Ok(-1);
            }
        }
    }
    Ok(rc)
}

/// `odoo.http.router.root`: the WSGI application served by the server.
fn router_root() -> App {
    odoo_http::router::root()
}

/// `start(preload=None, stop=False)`: Start the odoo http server and cron
/// processor.
///
/// Python picks `Server = GeventServer or PreforkServer or ThreadedServer`
/// here; the port has no gevent (tokio) — the threaded mode is the
/// [`crate::server_threaded::ThreadedServer`], whose per-connection serving is
/// the `HTTPSocket` of odoo-http.
pub async fn start(preload: Option<Vec<String>>, stop: bool) -> OdooResult<i32> {
    load_server_wide_modules();
    // from odoo.http.router import root
    let root = router_root();

    let config = config::config();
    // if odoo.evented: server = GeventServer(root) — gevent is dropped (tokio),
    // the port is never evented.
    if config.workers != 0 {
        if config.test_enable {
            log::warn!("Unit testing in workers mode could fail; use --workers 0.");
        }
        // server = PreforkServer(root) (the running server)
        *server().await = Some(PreforkServer::new(root));
    } else {
        // The MALLOC_ARENA_MAX tuning (mallopt on glibc) is dropped: it exists
        // to keep glibc arenas small, which matters to a Python interpreter.
        // The threaded mode has no PreforkServer to install (`server` stays
        // unset, like Python before `server.run`); its serving path is the
        // `http_server_thread` of [`crate::server_threaded`], whose accepted
        // connections are served by the `HTTPSocket` of odoo-http.
        let threaded = std::sync::Arc::new(crate::server_threaded::ThreadedServer::new(()));
        let rc = threaded.run(preload, stop).await?;
        // if watcher: watcher.stop() — no watcher is ever started (see above)
        // like the legend of the phoenix, all ends with beginnings
        if server_phoenix() {
            _reexec(&[])?;
        }
        // return rc if rc else 0
        return Ok(rc);
    }

    // watcher: 'reload' in config['dev_mode'] and not odoo.evented
    let config = config::config();
    if config.dev_mode.iter().any(|m| m == "reload") {
        // if inotify: FSWatcherInotify(); elif watchdog: FSWatcherWatchdog();
        // else: the Python ImportError path — warn and disable. Neither
        // backend is a dependency of the port; adding the `notify` crate to
        // odoo-service enables the watchers of [`watchdog`].
        let module = if cfg!(target_os = "linux") { "inotify" } else { "watchdog" };
        log::warn!("'{module}' module not installed. Code autoreload feature is disabled");
    }

    let rc = {
        let mut running = server().await;
        let running = running.as_mut().expect("the server was just installed");
        running.run(preload.as_deref().unwrap_or(&[]), stop).await?
    };

    // if watcher: watcher.stop() — no watcher is ever started (see above)
    // like the legend of the phoenix, all ends with beginnings
    if server_phoenix() {
        _reexec(&[])?;
    }
    // return rc if rc else 0
    Ok(rc)
}

/// `restart()`: Restart the server.
pub fn restart() {
    #[cfg(windows)]
    {
        // run in a thread to let the current thread return response to the caller.
        std::thread::spawn(|| {
            let _ = _reexec(&[]);
        });
    }
    #[cfg(unix)]
    {
        // os.kill(server.pid, signal.SIGHUP): the SIGHUP handler of
        // PreforkServer sets server_phoenix and stops the main loop.
        let pid = server_blocking_pid();
        let result = unsafe { libc::kill(pid as libc::pid_t, libc::SIGHUP) };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            log::error!("os.kill({pid}, SIGHUP) failed: {error}");
        }
    }
}

/// The pid of the running server for [`restart`] (Python reads the `server`
/// global; the global lives behind an async mutex here, and `restart` is the
/// sync `os.kill` call site — read the installed pid without the runtime).
#[cfg(unix)]
fn server_blocking_pid() -> u32 {
    SERVER
        .blocking_lock()
        .as_ref()
        .map(|server| server.base.pid)
        .unwrap_or_else(std::process::id)
}

/// Python: `Server = ThreadedServer or GeventServer or PreforkServer`, chosen
/// by the configuration in [`start`]. The port has a single multiprocess
/// server: the gevent and threaded modes are served by the axum server of
/// `odoo-http` (docs/HTTP_DESIGN.md §9, units service-threaded /
/// http-server), so `Server` is always [`PreforkServer`].
pub type Server = PreforkServer;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pipe_ping_and_empty_pipe() {
        let pipe = pipe_new();
        assert!(!pipe.has_pending());
        // pipe_ping wakes the reader
        pipe_ping(&pipe);
        assert!(pipe.has_pending());
        // a stored ping is delivered immediately (the read end is ready)
        pipe.wait().await;
        // empty_pipe drains the pipe
        empty_pipe(&pipe);
        assert!(!pipe.has_pending());
    }

    #[test]
    fn pipe_capacity_drops_pings() {
        let pipe = pipe_new();
        for _ in 0..(PIPE_CAPACITY + 100) {
            pipe_ping(&pipe);
        }
        // the pings beyond the capacity are dropped, not queued forever
        assert!(pipe.has_pending());
        empty_pipe(&pipe);
        assert!(!pipe.has_pending());
    }

    #[test]
    fn limit_memory_hard_selection() {
        // not evented: the plain limit applies
        assert_eq!(limit_memory_hard_value(false, 100, Some(50)), Some(100));
        assert_eq!(limit_memory_hard_value(false, 100, None), Some(100));
        // evented with a gevent override: the override applies
        assert_eq!(limit_memory_hard_value(true, 100, Some(50)), Some(50));
        // a zero gevent override is falsy in Python: it does not apply
        assert_eq!(limit_memory_hard_value(true, 100, Some(0)), Some(100));
        assert_eq!(limit_memory_hard_value(true, 100, None), Some(100));
        // a zero limit disables the rlimit
        assert_eq!(limit_memory_hard_value(false, 0, Some(50)), None);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn set_limit_memory_hard_is_a_noop_off_linux() {
        // platform.system() != 'Linux': return
        set_limit_memory_hard();
    }

    #[tokio::test]
    async fn cron_database_list_uses_db_name_first() {
        let db_names = vec!["db1".to_string(), "db2".to_string()];
        // config['db_name'] set: list_dbs is not called (the closure only
        // builds its future, awaiting it would panic)
        let listed = cron_database_list_with(Some(db_names.clone()), || {
            Box::pin(async { panic!("list_dbs must not be called when db_name is set") })
        })
        .await
        .unwrap();
        assert_eq!(listed, db_names);
        // an empty db_name is falsy: list_dbs(force=True)
        let listed = cron_database_list_with(Some(Vec::new()), || {
            Box::pin(async { Ok(vec!["from_list_dbs".to_string()]) })
        })
        .await
        .unwrap();
        assert_eq!(listed, vec!["from_list_dbs".to_string()]);
        let listed = cron_database_list_with(None, || {
            Box::pin(async { Ok(vec!["from_list_dbs".to_string()]) })
        })
        .await
        .unwrap();
        assert_eq!(listed, vec!["from_list_dbs".to_string()]);
    }

    #[test]
    fn reexec_args_rules() {
        let exe = Path::new("/usr/bin/odoo");
        let argv = |items: &[&str]| -> Vec<String> { items.iter().map(|s| s.to_string()).collect() };
        let updated = |items: &[&str]| -> Vec<String> { items.iter().map(|s| s.to_string()).collect() };

        // the binary is already argv[0]: append -u <modules>
        let args =
            reexec_args(Some(&updated(&["a", "b"])), &argv(&["/usr/bin/odoo", "-d", "db"]), exe)
                .unwrap();
        assert_eq!(args, argv(&["/usr/bin/odoo", "-d", "db", "-u", "a,b"]));

        // the basename of the binary also counts (exe = os.path.basename(sys.executable))
        let args = reexec_args(None, &argv(&["odoo", "-d", "db"]), exe).unwrap();
        assert_eq!(args, argv(&["odoo", "-d", "db"]));

        // no binary in argv: prepend it
        let args = reexec_args(None, &argv(&["-d", "db"]), exe).unwrap();
        assert_eq!(args, argv(&["/usr/bin/odoo", "-d", "db"]));

        // empty argv: just the binary
        let args = reexec_args(None, &argv(&[]), exe).unwrap();
        assert_eq!(args, argv(&["/usr/bin/odoo"]));

        // no updated modules: no -u
        let args = reexec_args(Some(&updated(&[])), &argv(&["/usr/bin/odoo"]), exe).unwrap();
        assert_eq!(args, argv(&["/usr/bin/odoo"]));
    }

    #[test]
    fn registries_lru_size_rules() {
        // the environment wins
        let getenv = |_: &str| Some("100".to_string());
        assert_eq!(registries_lru_size(&getenv, 1, 42, true, 2048).unwrap(), 100);
        // unset, posix: the memory-based sizing (2048MiB / 15MiB per registry)
        let getenv = |_: &str| None;
        assert_eq!(registries_lru_size(&getenv, 1, 42, true, 2048 * 1024 * 1024).unwrap(), 136);
        // limit_memory_soft <= 0 falls back to 2048MiB
        assert_eq!(registries_lru_size(&getenv, 1, 42, true, 0).unwrap(), 136);
        // a small limit rounds down to at least one
        assert_eq!(registries_lru_size(&getenv, 1, 42, true, 1024 * 1024).unwrap(), 1);
        // unset, not posix: the database count wins above the default count
        assert_eq!(registries_lru_size(&getenv, 50, 42, false, 2048).unwrap(), 50);
        assert_eq!(registries_lru_size(&getenv, 10, 42, false, 2048).unwrap(), 0);
        // a non-numeric value raises (int(...) of the Python source)
        let getenv = |_: &str| Some("abc".to_string());
        assert!(registries_lru_size(&getenv, 1, 42, false, 2048).is_err());
    }

    #[test]
    fn common_server_defaults() {
        let mut config = Config::default();
        config.http_interface = String::new();
        config.http_port = 8070;
        let server = CommonServer::new_with_config(odoo_http::router::root(), &config);
        // config['http_interface'] or '0.0.0.0'
        assert_eq!(server.interface, "0.0.0.0");
        assert_eq!(server.port, 8070);
        assert_eq!(server.pid, std::process::id());

        config.http_interface = "127.0.0.1".to_string();
        let server = CommonServer::new_with_config(odoo_http::router::root(), &config);
        assert_eq!(server.interface, "127.0.0.1");
    }

    #[test]
    fn on_stop_callbacks_run_and_are_kept() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls2 = Arc::clone(&calls);
        CommonServer::on_stop(Box::new(move || {
            calls2.fetch_add(1, Ordering::SeqCst);
        }));
        let panics = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let panics2 = Arc::clone(&panics);
        CommonServer::on_stop(Box::new(move || {
            panics2.fetch_add(1, Ordering::SeqCst);
            panic!("on_stop callback failed");
        }));
        let server = CommonServer::new(odoo_http::router::root());
        server.stop();
        // both callbacks ran, the failing one was caught
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(panics.load(Ordering::SeqCst), 1);
        // the class attribute is kept: a second stop runs them again
        server.stop();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // leave the global list empty for the other tests
        ON_STOP_FUNCS.lock().unwrap().clear();
    }
}
