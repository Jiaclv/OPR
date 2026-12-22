//! Port of `odoo/service/server.py` lines 1148–1411 (unit service-workers):
//! the worker processes of the prefork server — [`Worker`] (the base class),
//! [`WorkerHTTP`] (HTTP request workers) and [`WorkerCron`] (cron workers).
//!
//! Python forks its workers (`PreforkServer.worker_spawn`): the child
//! inherits the server object (`multi`) and runs `worker.run()` in the
//! parent's image. The port re-executes the server binary instead
//! (`--worker=<http|cron>`, see the service-server status file): the child
//! rebuilds a [`PreforkServer`] from its configuration, sets the listening
//! socket and hands it to [`WorkerHTTP::new`] / [`WorkerCron::new`].
//!
//! Rust has no inheritance: `WorkerHTTP` and `WorkerCron` hold their `Worker`
//! as `base` and override its methods through the [`WorkerSubclass`] trait;
//! the shared loop of `Worker.run` / `Worker._runloop` is [`worker_run`] /
//! [`worker_runloop`], generic over [`WorkerSubclass`].

use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use odoo::config;
use odoo::prelude::*;
use odoo::sql_db::{self, Cursor};
use odoo_tools::misc::{real_time, OrderedSet};

use crate::server::{
    cron_database_list, current_process_memory, empty_pipe, heartbeat, os_getppid as getppid,
    pipe_new, pipe_ping, set_limit_memory_hard, PreforkServer, Signal, SignalPipe, SLEEP_INTERVAL,
};

// ----------------------------------------------------------
// `Worker` (the lines 1148–1276 of the Python source)
// ----------------------------------------------------------

/// Workers.
///
/// The fields `self.wakeup_fd_r` / `self.wakeup_fd_w` of the Python source
/// are the two ends of `self.eintr_pipe`; the port's [`SignalPipe`] unifies
/// them (`wait()` is the read end, [`pipe_ping`] the write end).
pub struct Worker {
    /// `self.multi`: the server this worker was spawned by (the Python source
    /// reads `multi.timeout`, `multi.limit_request`, `multi.beat` and
    /// `multi.socket` on it).
    pub multi: PreforkServer,
    /// `self.watchdog_time` (`time.time()`).
    pub watchdog_time: f64,
    /// `self.watchdog_pipe` (`pipe_new()`): the heartbeat the parent selects
    /// on. The port's pipes are process-local, so the cross-process
    /// heartbeat needs the real worker design of the service-server unit.
    pub watchdog_pipe: SignalPipe,
    /// `self.eintr_pipe` (`pipe_new()`): the wakeup pipe of the signal
    /// handlers (`self.wakeup_fd_r` / `self.wakeup_fd_w`).
    pub eintr_pipe: Arc<SignalPipe>,
    /// `self.watchdog_timeout`: `None` when no watchdog is desired.
    pub watchdog_timeout: Option<f64>,
    /// `self.ppid` (`os.getpid()` at construction).
    pub ppid: u32,
    /// `self.pid` (`None` until `start()`).
    pub pid: Option<u32>,
    /// `self.alive`: an `Arc<AtomicBool>` because the signal handler tasks
    /// ([`Worker::start`]) share it with the loop.
    pub alive: Arc<AtomicBool>,
    /// The `raise Exception("CPU time limit exceeded.")` of
    /// `signal_time_expired_handler`, recorded as a flag (there is no
    /// raising a signal handler exception into the loop in the port).
    pub failed: Arc<AtomicBool>,
    /// `self.request_max` (should we rename into lifetime ?).
    pub request_max: i64,
    /// `self.request_count`.
    pub request_count: i64,
    /// `self.__class__.__name__` (the proctitle and the logger child name).
    pub class_name: &'static str,
    /// `self.logger` (`_logger.getChild(self.__class__.__name__)`).
    pub logger: String,
    /// The cross-process heartbeat of the re-exec design ([`heartbeat::
    /// Heartbeat`]): `_runloop`'s watchdog ping reaches the parent through it
    /// (Python: the forked child writes into the shared watchdog pipe).
    /// `None` when the worker was not spawned by a prefork parent (the unit
    /// tests, the direct `Worker::new` callers).
    pub heartbeat: Option<heartbeat::Heartbeat>,
}

impl Worker {
    /// `Worker.__init__(multi)`.
    pub fn new(multi: PreforkServer) -> Worker {
        Worker::new_with_class(multi, "Worker")
    }

    /// [`Worker::new`] with the `self.__class__.__name__` of the subclass
    /// (the logger child name and the proctitle of the Python source).
    pub fn new_with_class(multi: PreforkServer, class_name: &'static str) -> Worker {
        Worker {
            watchdog_time: real_time(),
            watchdog_pipe: pipe_new(),
            eintr_pipe: Arc::new(pipe_new()),
            // Can be set to None if no watchdog is desired.
            watchdog_timeout: Some(multi.timeout),
            // self.ppid = os.getpid() of the parent image: a re-executed
            // worker receives it in ODOO_WORKER_PPID (the entry point of
            // `crate::cli_command::main` overrides this default)
            ppid: std::process::id(),
            pid: None,
            alive: Arc::new(AtomicBool::new(true)),
            failed: Arc::new(AtomicBool::new(false)),
            // should we rename into lifetime ?
            request_max: multi.limit_request,
            request_count: 0,
            class_name,
            logger: format!("odoo.service.server.{class_name}"),
            heartbeat: None,
            multi,
        }
    }

    /// `setproctitle(title="")`: rename the process
    /// (`setproctitle('odoo: %s %s %s' % (self.__class__.__name__, self.pid,
    /// title))`). There is no process-title API in std and no setproctitle
    /// dependency in the port: the title is dropped (see the status file).
    pub fn setproctitle(&self, title: &str) {
        log::debug!(target: self.logger.as_str(), "setproctitle('odoo: {} {:?} {title}')", self.class_name, self.pid);
    }

    /// The watchdog ping of `_runloop` that crosses the process border
    /// (`pipe_ping(self.watchdog_pipe)` reaches the parent's select through
    /// the heartbeat connection of the re-exec design).
    pub fn heartbeat_ping(&self) {
        if let Some(heartbeat) = &self.heartbeat {
            heartbeat.ping();
        }
    }

    /// `close()`: release the worker's pipes.
    pub fn close(&self) {
        // os.close(self.watchdog_pipe[0]); os.close(self.watchdog_pipe[1])
        empty_pipe(&self.watchdog_pipe);
        // os.close(self.eintr_pipe[0]); os.close(self.eintr_pipe[1])
        empty_pipe(&self.eintr_pipe);
    }

    /// `signal_handler(sig, frame)`: leave the loop (`self.alive = False`).
    /// The `frame` argument of the Python handler is dropped.
    pub fn signal_handler(&self, sig: Signal) {
        let _ = sig; // the Python body ignores the signal
        Worker::handle_signal(&self.alive, &self.eintr_pipe);
    }

    /// The effect of `self.signal_handler(sig)` on the pieces the signal
    /// tasks of [`Worker::start`] own: `self.alive = False`, plus the ping
    /// that stands in for `signal.set_wakeup_fd(self.wakeup_fd_w)` (a caught
    /// signal writes to the wakeup pipe so an in-flight `select` returns).
    pub fn handle_signal(alive: &AtomicBool, wakeup: &SignalPipe) {
        alive.store(false, Ordering::SeqCst);
        pipe_ping(wakeup);
    }

    /// `signal_time_expired_handler(n, stack)`: the SIGXCPU handler. The `n`
    /// and `stack` arguments of the Python handler are dropped.
    pub fn signal_time_expired_handler(&self) {
        // TODO: print actual RUSAGE_SELF (since last check_limits) instead of
        //       just repeating the config setting
        log::info!(
            target: self.logger.as_str(),
            "CPU time limit ({}) reached.",
            config::config().limit_time_cpu
        );
        // We dont suicide in such case: the Python source raises
        // `Exception("CPU time limit exceeded.")` into the loop; the port
        // records the failure ([`Worker::handle_time_expired`], the
        // `SystemExit(1)` of `_runloop`'s `except BaseException` arm)
        // instead of raising across the loop.
        Worker::handle_time_expired(&self.failed, &self.eintr_pipe);
    }

    /// The shared effect of the SIGXCPU tasks: record the failure and ping
    /// the wakeup pipe (the `set_wakeup_fd` byte of the Python source).
    pub fn handle_time_expired(failed: &AtomicBool, wakeup: &SignalPipe) {
        failed.store(true, Ordering::SeqCst);
        pipe_ping(wakeup);
    }

    /// `sleep()`: wait for the wakeup pipe, the listening socket or the beat
    /// (`select.select([self.multi.socket, self.wakeup_fd_r], [], [],
    /// self.multi.beat)`), then clear the wakeup pipe.
    ///
    /// The `except OSError ... errno.EINTR` dance of the Python source is
    /// dropped: tokio has no interrupted syscalls.
    pub async fn sleep(&self) {
        let beat = Duration::from_secs_f64(self.multi.beat);
        let socket_ready = async {
            match self.multi.socket.as_ref() {
                // the read end of a listening socket is ready when a
                // connection is pending
                Some(socket) => {
                    let _ = socket.accept().await;
                }
                None => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            () = socket_ready => {}
            () = self.eintr_pipe.wait() => {}
            () = tokio::time::sleep(beat) => {}
        }
        // clear wakeup pipe if we were interrupted
        empty_pipe(&self.eintr_pipe);
    }

    /// `check_limits()`: leave the loop when the parent died, the request
    /// budget is exhausted or the memory limit is reached.
    pub fn check_limits(&self) {
        // If our parent changed suicide
        let parent_changed = self.ppid != getppid();
        // memory = memory_info(psutil.Process(os.getpid()))  # TODO: optimize this line
        let memory = current_process_memory();
        self.check_limits_with(parent_changed, memory);
    }

    /// The decision logic of [`Worker::check_limits`] on injectable inputs
    /// (`parent_changed` is the `self.ppid != os.getppid()` test, `memory`
    /// the `memory_info(psutil.Process(os.getpid()))` value — the tests).
    pub fn check_limits_with(&self, parent_changed: bool, memory: u64) {
        // If our parent changed suicide
        if parent_changed {
            log::info!(target: self.logger.as_str(), "Parent changed");
            self.set_alive(false);
        }
        // check for lifetime
        if self.request_count >= self.request_max {
            log::info!(target: self.logger.as_str(), "Max request ({}) reached.", self.request_count);
            self.set_alive(false);
        }
        // Reset the worker if it consumes too much memory (e.g. caused by a memory leak).
        let limit_memory_soft = config::config().limit_memory_soft;
        if limit_memory_soft != 0 && memory as i64 > limit_memory_soft {
            log::info!(target: self.logger.as_str(), "Virtual memory limit ({}) reached.", memory);
            self.set_alive(false); // Commit suicide after the request.
        }

        set_limit_memory_hard();

        // update RLIMIT_CPU so limit_time_cpu applies per unit of work
        // (the Python source imports `resource` under `os.name == 'posix'`;
        // on Windows this code would NameError, the prefork server is
        // posix-only there)
        #[cfg(unix)]
        update_rlimit_cpu();
    }

    /// `process_work()`: one unit of work (empty in the base class).
    pub async fn process_work(&mut self) -> OdooResult<()> {
        Ok(())
    }

    /// `start()`: initialize the worker process.
    pub async fn start(&mut self) -> OdooResult<()> {
        self.pid = Some(std::process::id());
        self.setproctitle("");
        log::info!(target: self.logger.as_str(), "Alive");
        // Reseed the random number generator: Dropped — the port never forks,
        // a re-executed worker starts with a freshly seeded generator.
        if self.multi.socket.is_some() {
            // Prevent fd inheritance: close_on_exec + setblocking(0) —
            // Dropped: there is no fork to leak fds to, and the tokio
            // listener is non-blocking by construction.
        }

        // signal.signal(signal.SIGINT, self.signal_handler)
        #[cfg(unix)]
        {
            let alive = Arc::clone(&self.alive);
            let wakeup = Arc::clone(&self.eintr_pipe);
            tokio::spawn(async move {
                use tokio::signal::unix::{signal, SignalKind};
                if let Ok(mut stream) = signal(SignalKind::interrupt()) {
                    while stream.recv().await.is_some() {
                        Worker::handle_signal(&alive, &wakeup);
                    }
                }
            });
        }
        #[cfg(windows)]
        {
            // Ctrl-C is the Windows SIGINT equivalent.
            let alive = Arc::clone(&self.alive);
            let wakeup = Arc::clone(&self.eintr_pipe);
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    Worker::handle_signal(&alive, &wakeup);
                }
            });
        }

        // signal.signal(signal.SIGXCPU, self.signal_time_expired_handler)
        #[cfg(unix)]
        {
            let failed = Arc::clone(&self.failed);
            let wakeup = Arc::clone(&self.eintr_pipe);
            tokio::spawn(async move {
                use tokio::signal::unix::{signal, SignalKind};
                if let Ok(mut stream) = signal(SignalKind::xcpu()) {
                    while stream.recv().await.is_some() {
                        Worker::handle_time_expired(&failed, &wakeup);
                    }
                }
            });
        }
        #[cfg(windows)]
        {
            // no SIGXCPU on Windows: the handler of the Python source has no
            // console equivalent to register
        }

        // signal.signal(SIGTERM/SIGHUP/SIGCHLD/SIGTTIN/SIGTTOU, SIG_DFL):
        // the port registers no stream for them and the re-exec already
        // reset their disposition, so the OS default is in force.
        // signal.set_wakeup_fd(self.wakeup_fd_w): folded into the wakeup ping
        // of the handlers above ([`Worker::handle_signal`],
        // [`Worker::handle_time_expired`]).
        Ok(())
    }

    /// `stop()`: release the worker's resources (empty in the base class).
    pub async fn stop(&mut self) {}

    /// `self.alive = ...` (an `Arc<AtomicBool>`: the signal tasks share it).
    pub fn set_alive(&self, value: bool) {
        self.alive.store(value, Ordering::SeqCst);
    }

    /// `while self.alive`.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// The recorded `raise` of `signal_time_expired_handler` (SIGXCPU).
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::SeqCst)
    }
}

/// The RLIMIT_CPU refresh of `check_limits`
/// (`resource.setrlimit(resource.RLIMIT_CPU, (int(cpu_time +
/// config['limit_time_cpu']), hard))` after a `resource.getrusage` read).
#[cfg(unix)]
fn update_rlimit_cpu() {
    let mut rusage = libc::rusage {
        ru_utime: libc::timeval { tv_sec: 0, tv_usec: 0 },
        ru_stime: libc::timeval { tv_sec: 0, tv_usec: 0 },
        ru_maxrss: 0,
        ru_ixrss: 0,
        ru_idrss: 0,
        ru_isrss: 0,
        ru_minflt: 0,
        ru_majflt: 0,
        ru_nswap: 0,
        ru_inblock: 0,
        ru_oublock: 0,
        ru_msgsnd: 0,
        ru_msgrcv: 0,
        ru_nsignals: 0,
        ru_nvcsw: 0,
        ru_nivcsw: 0,
    };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut rusage) } != 0 {
        let error = std::io::Error::last_os_error();
        log::warn!("getrusage(RUSAGE_SELF) failed: {error}");
        return;
    }
    // cpu_time = r.ru_utime + r.ru_stime
    let cpu_time =
        rusage.ru_utime.tv_sec as f64 + rusage.ru_utime.tv_usec as f64 / 1e6
            + rusage.ru_stime.tv_sec as f64
            + rusage.ru_stime.tv_usec as f64 / 1e6;
    // _soft, hard = resource.getrlimit(resource.RLIMIT_CPU)
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    if unsafe { libc::getrlimit(libc::RLIMIT_CPU, &mut limit) } != 0 {
        let error = std::io::Error::last_os_error();
        log::warn!("getrlimit(RLIMIT_CPU) failed: {error}");
        return;
    }
    // resource.setrlimit(resource.RLIMIT_CPU, (int(cpu_time + config['limit_time_cpu']), hard))
    limit.rlim_cur = (cpu_time + config::config().limit_time_cpu as f64) as libc::rlim_t;
    if unsafe { libc::setrlimit(libc::RLIMIT_CPU, &limit) } != 0 {
        let error = std::io::Error::last_os_error();
        log::warn!("setrlimit(RLIMIT_CPU, {}) failed: {error}", limit.rlim_cur);
    }
}

// ----------------------------------------------------------
// The inherited `run` / `_runloop` (the lines 1248–1276 of the
// Python source) and the subclass overrides
// ----------------------------------------------------------

/// The subclass overrides of `Worker` (`WorkerHTTP`, `WorkerCron`): the
/// methods the shared loop dispatches to, plus the `Worker` state accessor.
/// Rust has no inheritance; the subclasses hold the `Worker` as `base`.
pub trait WorkerSubclass {
    /// The `Worker` state (`self`, in the Python source).
    fn base(&self) -> &Worker;
    /// The `Worker` state, mutably.
    fn base_mut(&mut self) -> &mut Worker;
    /// `start()`.
    fn start(&mut self) -> impl Future<Output = OdooResult<()>> + Send;
    /// `sleep()`.
    fn sleep(&mut self) -> impl Future<Output = OdooResult<()>> + Send;
    /// `check_limits()`.
    fn check_limits(&mut self);
    /// `process_work()`.
    fn process_work(&mut self) -> impl Future<Output = OdooResult<()>> + Send;
    /// `stop()`.
    fn stop(&mut self) -> impl Future<Output = ()> + Send;
}

/// `Worker.run()`: start the worker, run the work loop, log the exit and
/// stop. The Python source runs `_runloop` in a daemon thread so the main
/// thread can receive signals; the port's signal handlers are tokio tasks
/// ([`Worker::start`]) and the loop runs in the caller's task, so the thread
/// split is dropped.
///
/// Returns the child process exit code: `0` on a clean stop, `1` for the
/// `SystemExit(1)` of `_runloop`'s `except BaseException` arm (the Python
/// `SystemExit` is swallowed by the daemon thread; the port returns it to
/// the re-exec child entry point instead).
async fn worker_run<W: WorkerSubclass>(w: &mut W) -> OdooResult<i32> {
    w.start().await?;
    let exit_code = worker_runloop(w).await;
    log::info!(
        target: w.base().logger.as_str(),
        "Exiting cleanly. request_count: {}, registry count: {}.",
        w.base().request_count,
        odoo_orm::registry::Registry::all().len()
    );
    w.stop().await;
    Ok(exit_code)
}

/// `Worker._runloop()`: `while self.alive: check_limits, ping the watchdog,
/// sleep, process_work`.
///
/// The `signal.pthread_sigmask(signal.SIG_BLOCK, ...)` of the Python source
/// is dropped: the port's signal handlers are tokio tasks, there is no
/// signal mask to pin on the loop.
async fn worker_runloop<W: WorkerSubclass>(w: &mut W) -> i32 {
    loop {
        if !w.base().is_alive() {
            break;
        }
        match worker_beat(w).await {
            Ok(true) => break, // `if not self.alive: break`
            Ok(false) => {}
            Err(exc) => {
                // except BaseException: self.logger.exception(...); raise SystemExit(1)
                log::error!(
                    target: w.base().logger.as_str(),
                    "Exception occurred, exiting... {}",
                    exc
                );
                return 1;
            }
        }
    }
    // the recorded CPU-time-limit "raise" of signal_time_expired_handler
    // (the Python source raises into the `except BaseException` arm)
    if w.base().failed() {
        return 1;
    }
    0
}

/// One iteration of the `_runloop` body. `Ok(true)` breaks the loop.
async fn worker_beat<W: WorkerSubclass>(w: &mut W) -> OdooResult<bool> {
    w.check_limits();
    pipe_ping(&w.base().watchdog_pipe);
    // the cross-process copy of the ping (Python: the forked child writes
    // into the shared pipe; the port sends a byte on the heartbeat
    // connection — see `crate::server::heartbeat`)
    w.base().heartbeat_ping();
    w.sleep().await?;
    if !w.base().is_alive() {
        return Ok(true);
    }
    // the SIGXCPU "raise" of signal_time_expired_handler: the port records
    // the failure and leaves before process_work (the `SystemExit(1)`)
    if w.base().failed() {
        return Ok(true);
    }
    w.process_work().await?;
    Ok(false)
}

impl WorkerSubclass for Worker {
    fn base(&self) -> &Worker {
        self
    }
    fn base_mut(&mut self) -> &mut Worker {
        self
    }
    async fn start(&mut self) -> OdooResult<()> {
        Worker::start(self).await
    }
    async fn sleep(&mut self) -> OdooResult<()> {
        Worker::sleep(self).await;
        Ok(())
    }
    fn check_limits(&mut self) {
        Worker::check_limits(self)
    }
    async fn process_work(&mut self) -> OdooResult<()> {
        Worker::process_work(self).await
    }
    async fn stop(&mut self) {
        Worker::stop(self).await
    }
}

impl Worker {
    /// `Worker(multi).run()` — the shared loop ([`worker_run`]).
    pub async fn run(&mut self) -> OdooResult<i32> {
        worker_run(self).await
    }
}

// ----------------------------------------------------------
// `WorkerHTTP` (the lines 1279–1311 of the Python source)
// ----------------------------------------------------------

/// HTTP Request workers.
pub struct WorkerHTTP {
    /// The `Worker` base (`super().__init__(multi)`).
    pub base: Worker,
    /// `self.sock_timeout`: the socket timeout of the served connections.
    pub sock_timeout: f64,
}

impl WorkerHTTP {
    /// `WorkerHTTP.__init__(multi)`.
    ///
    /// The ODOO_HTTP_SOCKET_TIMEOUT environment variable allows to control
    /// socket timeout for extreme latency situations. It's generally better
    /// to use a good buffering reverse proxy to quickly free workers rather
    /// than increasing this timeout to accommodate high network latencies &
    /// b/w saturation. This timeout is also essential to protect against
    /// accidental DoS due to idle HTTP connections.
    pub fn new(multi: PreforkServer) -> OdooResult<WorkerHTTP> {
        WorkerHTTP::new_with_env(multi, &|name| std::env::var(name).ok())
    }

    /// [`WorkerHTTP::new`] on an explicit environment (the tests).
    pub fn new_with_env(
        multi: PreforkServer,
        getenv: &dyn Fn(&str) -> Option<String>,
    ) -> OdooResult<WorkerHTTP> {
        let sock_timeout = sock_timeout_from_env(getenv)?;
        Ok(WorkerHTTP {
            base: Worker::new_with_class(multi, "WorkerHTTP"),
            sock_timeout,
        })
    }

    /// `process_request(client, addr)`: serve one accepted connection.
    pub async fn process_request(
        &mut self,
        client: tokio::net::TcpStream,
        addr: std::net::SocketAddr,
    ) -> OdooResult<()> {
        // client.setblocking(1); client.settimeout(self.sock_timeout) — the
        // port's connection is non-blocking by construction and the
        // per-connection read timeout belongs to the HTTP server unit.
        // client.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        let _ = client.set_nodelay(true);
        // Prevent fd inherientence close_on_exec — Dropped: no fork.
        // http_socket = HTTPSocket(client, addr); http_socket.process_request()
        // — served on its own task so the worker loop keeps accepting (a
        // slow connection must not stop the watchdog pings); the Python
        // source increments `request_count` after the serve returned, the
        // port counts the accepted connection (see the status file)
        tokio::spawn(odoo_http::server::HTTPSocket::new(client, addr).process_request());
        self.base.request_count += 1;
        Ok(())
    }

    /// `process_work()`: accept one connection and serve it.
    pub async fn process_work(&mut self) -> OdooResult<()> {
        // client, addr = self.multi.socket.accept()
        let listener = self
            .base
            .multi
            .socket
            .as_ref()
            .ok_or_else(|| OdooError::internal("'NoneType' object has no attribute 'accept'"))?;
        match listener.accept().await {
            Ok((client, addr)) => {
                // with client: contextvars.Context().run(self.process_request,
                // client, addr) — the client closes on drop (`with client:`)
                self.process_request(client, addr).await
            }
            // except (BlockingIOError, ConnectionAbortedError): pass —
            // BlockingIOError cannot happen (an async accept waits)
            Err(exc) if exc.kind() == std::io::ErrorKind::ConnectionAborted => Ok(()),
            Err(exc) => Err(OdooError::from(exc)),
        }
    }
}

/// The `sock_timeout` of `WorkerHTTP.__init__` (the injectable core):
/// `float(os.environ["ODOO_HTTP_SOCKET_TIMEOUT"])`, `2` when unset or empty.
pub fn sock_timeout_from_env(getenv: &dyn Fn(&str) -> Option<String>) -> OdooResult<f64> {
    match getenv("ODOO_HTTP_SOCKET_TIMEOUT") {
        // sock_timeout = float(sock_timeout) if sock_timeout else 2
        None => Ok(2.0),
        Some(value) if value.is_empty() => Ok(2.0),
        Some(value) => value.trim().parse::<f64>().map_err(|_| {
            OdooError::internal(format!("could not convert string to float: {value:?}"))
        }),
    }
}

impl WorkerSubclass for WorkerHTTP {
    fn base(&self) -> &Worker {
        &self.base
    }
    fn base_mut(&mut self) -> &mut Worker {
        &mut self.base
    }
    async fn start(&mut self) -> OdooResult<()> {
        Worker::start(&mut self.base).await
    }
    async fn sleep(&mut self) -> OdooResult<()> {
        Worker::sleep(&self.base).await;
        Ok(())
    }
    fn check_limits(&mut self) {
        Worker::check_limits(&self.base)
    }
    async fn process_work(&mut self) -> OdooResult<()> {
        WorkerHTTP::process_work(self).await
    }
    async fn stop(&mut self) {
        Worker::stop(&mut self.base).await
    }
}

impl WorkerHTTP {
    /// `WorkerHTTP(multi).run()` — the inherited `Worker.run`.
    pub async fn run(&mut self) -> OdooResult<i32> {
        worker_run(self).await
    }
}

// ----------------------------------------------------------
// `WorkerCron` (the lines 1314–1411 of the Python source)
// ----------------------------------------------------------

/// Cron workers.
pub struct WorkerCron {
    /// The `Worker` base (`super().__init__(multi)`).
    pub base: Worker,
    /// `self.alive_time` (`time.monotonic()`).
    pub alive_time: Instant,
    /// `self.dbcursor`: the dedicated connection of the cron worker (`None`
    /// until `start()`; the Python source raises `AttributeError` before).
    pub dbcursor: Option<Cursor>,
    /// `self.db_queue`: process_work() below processes a single database per
    /// call; db_queue keeps track of the databases to process (in order,
    /// from left to right).
    pub db_queue: VecDeque<String>,
    /// `self.db_count`.
    pub db_count: usize,
}

impl WorkerCron {
    /// `WorkerCron.__init__(multi)`.
    pub fn new(multi: PreforkServer) -> WorkerCron {
        let mut base = Worker::new_with_class(multi, "WorkerCron");
        // self.watchdog_timeout = multi.cron_timeout
        // Use a distinct value for CRON Worker
        base.watchdog_timeout = base.multi.cron_timeout;
        WorkerCron {
            base,
            alive_time: Instant::now(),
            dbcursor: None,
            db_queue: VecDeque::new(),
            db_count: 0,
        }
    }

    /// `sleep()`: really sleep once all the databases have been processed
    /// (`select.select([self.wakeup_fd_r, self.dbcursor._cnx], [], [],
    /// interval)` then the stagger and `self.dbcursor._cnx.poll()`).
    ///
    /// The pg-connection end of the Python `select` is the
    /// [`poll_pg_connection`] seam: the sqlx simple-query cursor gives no
    /// access to LISTEN/NOTIFY, so the port selects on the wakeup pipe and
    /// the timeout only. The `except OSError ... errno.EINTR` dance is
    /// dropped (tokio has no interrupted syscalls).
    pub async fn sleep(&mut self) -> OdooResult<()> {
        if self.db_queue.is_empty() {
            let (interval, stagger) =
                chorus_intervals(self.base.pid.expect("Worker.pid is set by start()"));
            // simulate interruptible sleep with select(wakeup_fd, timeout)
            tokio::select! {
                () = self.base.eintr_pipe.wait() => {}
                () = tokio::time::sleep(Duration::from_secs_f64(interval)) => {}
            }
            // clear pg_conn/wakeup pipe if we were interrupted
            tokio::time::sleep(Duration::from_secs_f64(stagger)).await;
            if let Some(cursor) = self.dbcursor.as_ref() {
                poll_pg_connection(cursor).await?;
            }
            empty_pipe(&self.base.eintr_pipe);
        }
        Ok(())
    }

    /// `check_limits()`: the `Worker.check_limits` limits, plus the max age
    /// of the cron worker.
    pub fn check_limits(&mut self) {
        // If our parent changed suicide
        let parent_changed = self.base.ppid != getppid();
        let memory = current_process_memory();
        self.check_limits_with(parent_changed, memory);
    }

    /// The decision logic of [`WorkerCron::check_limits`] on injectable
    /// inputs (see [`Worker::check_limits_with`]).
    pub fn check_limits_with(&mut self, parent_changed: bool, memory: u64) {
        Worker::check_limits_with(&self.base, parent_changed, memory);

        let limit_time_worker_cron = config::config().limit_time_worker_cron;
        if limit_time_worker_cron > 0
            && self.alive_time.elapsed().as_secs_f64() > limit_time_worker_cron as f64
        {
            log::info!(target: self.base.logger.as_str(), "Max age ({}s) reached.", limit_time_worker_cron);
            self.base.set_alive(false);
        }
    }

    /// `process_work()`: process a single database.
    pub async fn process_work(&mut self) -> OdooResult<()> {
        log::debug!(target: self.base.logger.as_str(), "polling for jobs");

        if self.db_queue.is_empty() {
            // list databases
            let db_names = OrderedSet::new(cron_database_list().await?);
            // pg_conn = self.dbcursor._cnx
            // notified = OrderedSet(notif.payload for notif in pg_conn.notifies
            //                        if notif.channel == 'cron_trigger')
            let notified = {
                let cursor = self.dbcursor.as_ref().ok_or_else(|| {
                    OdooError::internal("WorkerCron has no dbcursor (start() was not run)")
                })?;
                OrderedSet::new(pg_notifies(cursor)?)
            };
            // pg_conn.notifies.clear()  # free resources — [pg_notifies] drained them

            // add notified databases (in order) first in the queue
            self.db_queue = queue_databases(&db_names, &notified);
            self.db_count = self.db_queue.len();
            if self.db_count == 0 {
                return Ok(());
            }
        }

        // pop the leftmost element (because notified databases appear first)
        let db_name = self
            .db_queue
            .pop_front()
            .ok_or_else(|| OdooError::internal("empty db_queue"))?;
        self.base.setproctitle(&db_name);

        // from odoo.addons.base.models.ir_cron import IrCron
        // contextvars.Context().run(IrCron._process_jobs, db_name) — the port
        // calls the model method by name (docs/ORM_DESIGN.md §5): the base
        // addon registers `_process_jobs` on `ir.cron` (unit base).
        let registry = odoo_orm::registry::Registry::get_or_new(&db_name)?;
        let cr = registry.cursor(false).await?;
        let env = odoo_orm::environments::Environment::new(
            cr,
            odoo::init::SUPERUSER_ID,
            Object::new(),
            false,
            Arc::clone(&registry),
        )?;
        let _jobs = env
            .model("ir.cron")
            .call("_process_jobs", &[Value::from(db_name.as_str())], &Object::new())
            .await?;

        // dont keep cursors in multi database mode
        if self.db_count > 1 {
            sql_db::close_db(&db_name).await;
        }

        self.base.request_count += 1;
        if self.base.request_count >= self.base.request_max
            && self.base.request_max < self.db_count as i64
        {
            log::error!(
                target: self.base.logger.as_str(),
                "There are more dabatases to process than allowed by the `limit_request` \
                 configuration variable: {} more.",
                self.db_count as i64 - self.base.request_max
            );
        }
        Ok(())
    }

    /// `start()`: nice the worker, run the `Worker.start` initialization
    /// without the http socket, then open the dedicated connection of the
    /// cron worker and LISTEN on `cron_trigger`.
    pub async fn start(&mut self) -> OdooResult<()> {
        // os.nice(10)     # mommy always told me to be nice with others...
        os_nice(10);
        Worker::start(&mut self.base).await?;
        // if self.multi.socket: self.multi.socket.close() — the listener
        // closes on drop; the cron worker does not serve http.
        self.base.multi.socket = None;

        // if registries_size := os.environ.get('ODOO_REGISTRY_LRU_SIZE_CRON'):
        //     Registry.registries.count = int(registries_size)
        if let Some(registries_size) =
            std::env::var("ODOO_REGISTRY_LRU_SIZE_CRON").ok().filter(|value| !value.is_empty())
        {
            let registries_size: i64 = registries_size.trim().parse().map_err(|_| {
                OdooError::internal(format!(
                    "invalid literal for int() with base 10: {registries_size:?}"
                ))
            })?;
            set_registries_count_cron(registries_size.max(0) as usize);
        }

        // dbconn = sql_db.db_connect(config['db_system']); self.dbcursor = dbconn.cursor()
        let db_system =
            config::config().db_system.clone().unwrap_or_else(|| "postgres".to_string());
        let dbconn = sql_db::db_connect(&db_system, false, false)?;
        self.dbcursor = Some(dbconn.cursor(None).await?);
        let cursor = self.dbcursor.as_ref().expect("the cursor was just opened");

        // LISTEN / NOTIFY doesn't work in recovery mode
        cursor.execute("SELECT pg_is_in_recovery()", &[]).await?;
        let row = cursor
            .fetchone()
            .await?
            .ok_or_else(|| OdooError::internal("SELECT pg_is_in_recovery() returned no row"))?;
        let in_recovery = row.first().map(|v| v.is_truthy()).unwrap_or(false);
        if !in_recovery {
            cursor.execute("LISTEN cron_trigger", &[]).await?;
        } else {
            log::warn!(
                target: self.base.logger.as_str(),
                "PG cluster in recovery mode, cron trigger not activated"
            );
        }
        cursor.commit().await?;
        Ok(())
    }

    /// `stop()`: close the dedicated connection.
    pub async fn stop(&mut self) {
        // super().stop() — empty in the Python source
        if let Some(cursor) = self.dbcursor.take() {
            // self.dbcursor._cnx.close(); self.dbcursor.close() — the port
            // closes the pool of the connection's database, then the cursor
            // (closing a psycopg2 cursor twice is a no-op)
            sql_db::close_db(cursor.dbname()).await;
            let _ = cursor.close().await;
        }
    }
}

/// `os.nice(10)` — the niceness of the cron worker (`os.nice` is unix-only
/// in the Python source: `AttributeError` on Windows).
#[cfg(unix)]
fn os_nice(increment: i32) {
    // os.nice(increment); a failure is an OSError the Python source would
    // raise into start() — the port logs it and goes on
    let result = unsafe { libc::nice(increment) };
    if result == -1 {
        let error = std::io::Error::last_os_error();
        log::warn!("os.nice({increment}) failed: {error}");
    }
}

#[cfg(not(unix))]
fn os_nice(_increment: i32) {}

/// `Registry.registries.count = int(registries_size)`: the odoo-orm shim
/// exposes no setter for the LRU count (the same gap as server.rs's
/// `set_registries_count` for the parent).
fn set_registries_count_cron(_registries_size: usize) {
    todo!("TODO(port): service/server.py:1395 Registry.registries.count = ...: no setter for \
           the LRU count in the odoo-orm shim (unit orm-registry)")
}

/// The two sleep durations of `WorkerCron.sleep` (the injectable core): the
/// `SLEEP_INTERVAL + self.pid % 10  # chorus effect` select timeout and the
/// `time.sleep(self.pid / 100 % .1)` stagger.
fn chorus_intervals(pid: u32) -> (f64, f64) {
    (SLEEP_INTERVAL + (pid % 10) as f64, pid as f64 / 100.0 % 0.1)
}

/// `pg_conn.notifies` filtered on the `cron_trigger` channel (the payloads
/// are database names), drained like the Python `pg_conn.notifies.clear()`.
/// The sqlx simple-query cursor gives no access to asynchronous
/// notifications, so the port cannot receive the LISTEN/NOTIFY events yet.
fn pg_notifies(_cursor: &Cursor) -> OdooResult<Vec<String>> {
    todo!("TODO(port): service/server.py:1357 pg_conn.notifies (LISTEN cron_trigger): no \
           notify/poll access through the sqlx simple-query cursor")
}

/// `self.dbcursor._cnx.poll()`: drain the connection's notifications between
/// two queries. Same gap as [`pg_notifies`].
async fn poll_pg_connection(_cursor: &Cursor) -> OdooResult<()> {
    todo!("TODO(port): service/server.py:1336 pg_conn.poll(): no notify/poll access through \
           the sqlx simple-query cursor")
}

/// The db_queue construction of `process_work` (the injectable core): the
/// notified databases that are listed come first (in notification order),
/// then the remaining listed databases (in list order).
pub fn queue_databases(
    db_names: &OrderedSet<String>,
    notified: &OrderedSet<String>,
) -> VecDeque<String> {
    let mut db_queue = VecDeque::new();
    // self.db_queue.extend(db for db in notified if db in db_names)
    db_queue.extend(notified.iter().filter(|db| db_names.contains(db)).cloned());
    // self.db_queue.extend(db for db in db_names if db not in notified)
    db_queue.extend(db_names.iter().filter(|db| !notified.contains(db)).cloned());
    db_queue
}

impl WorkerSubclass for WorkerCron {
    fn base(&self) -> &Worker {
        &self.base
    }
    fn base_mut(&mut self) -> &mut Worker {
        &mut self.base
    }
    async fn start(&mut self) -> OdooResult<()> {
        WorkerCron::start(self).await
    }
    async fn sleep(&mut self) -> OdooResult<()> {
        WorkerCron::sleep(self).await
    }
    fn check_limits(&mut self) {
        WorkerCron::check_limits(self)
    }
    async fn process_work(&mut self) -> OdooResult<()> {
        WorkerCron::process_work(self).await
    }
    async fn stop(&mut self) {
        WorkerCron::stop(self).await
    }
}

impl WorkerCron {
    /// `WorkerCron(multi).run()` — the inherited `Worker.run`.
    pub async fn run(&mut self) -> OdooResult<i32> {
        worker_run(self).await
    }
}

// ---------------------------------------------------------------------------
// The child side of the re-exec design (`worker_spawn`'s `worker.run()` arm)
// ---------------------------------------------------------------------------

/// The hidden `--worker=<http|cron>` entry point of the `odoo` binary: the
/// re-executed child of [`crate::server::prefork::PreforkServer::
/// worker_spawn`]. Python's `os.fork()` child keeps running `worker.run()`
/// in the parent's image; the port rebuilds the pieces the fork would have
/// shared from the configuration:
///
/// 1. `multi = PreforkServer(root)` — the server object the fork would have
///    inherited;
/// 2. `multi.socket` = the listening socket the parent passed in
///    `ODOO_HTTP_SOCKET_FD` (http worker);
/// 3. the heartbeat connection the parent listens on
///    ([`heartbeat::connect`]) and the parent pid (`ODOO_WORKER_PPID`, the
///    `self.ppid = os.getpid()` of the parent image);
///
/// then runs the worker and returns its exit code (the Python `exit()` /
/// `SystemExit(1)` of the child arm). `worker_class` is `"http"` or
/// `"cron"`; `args` are the command line arguments without the program path
/// and without the `--worker=` option (they go to the configuration parser,
/// like any command's `parse_config`).
pub async fn run_worker_entry(worker_class: &str, args: &[String]) -> i32 {
    // the worker is a regular command as far as the configuration goes
    if let Err(err) = crate::cli_command::parse_config(args) {
        eprintln!("{err}");
        return 2;
    }
    match run_worker_entry_inner(worker_class).await {
        Ok(code) => code,
        Err(exc) => {
            // except BaseException: self.logger.critical("Worker %s (%d):
            // uncaught error in main loop, exiting...", ...); SystemExit(1)
            let class_name = match worker_class {
                "http" => "WorkerHTTP",
                "cron" => "WorkerCron",
                _ => "Worker",
            };
            log::error!(
                target: format!("odoo.service.server.{class_name}").as_str(),
                "Worker {class_name} ({}): uncaught error in main loop, exiting... {exc}",
                std::process::id(),
            );
            1
        }
    }
}

/// The body of [`run_worker_entry`]: build the server object and the worker,
/// wire the inherited socket / heartbeat / parent pid, run.
async fn run_worker_entry_inner(worker_class: &str) -> OdooResult<i32> {
    // multi = PreforkServer(root)
    let multi = PreforkServer::new(odoo_http::router::root());
    // the pieces the fork would have shared
    let heartbeat = heartbeat::connect().await;
    let parent_pid = std::env::var(heartbeat::PARENT_PID_ENV)
        .ok()
        .and_then(|pid| pid.trim().parse::<u32>().ok());
    match worker_class {
        "http" => {
            // multi.socket: the listening socket of the parent (the Python
            // fork shares it); the fd passing is the unix-only reload/spawn
            // machinery of the prefork server
            #[cfg(unix)]
            let mut multi = multi;
            #[cfg(not(unix))]
            let multi = multi;
            #[cfg(unix)]
            if let Ok(fd_var) = std::env::var("ODOO_HTTP_SOCKET_FD") {
                // consumed once: the variable would leak to this process' own
                // children otherwise
                std::env::remove_var("ODOO_HTTP_SOCKET_FD");
                multi.socket = Some(PreforkServer::listener_from_env(&fd_var)?);
            }
            let mut worker = WorkerHTTP::new(multi)?;
            worker.base.heartbeat = heartbeat;
            if let Some(ppid) = parent_pid {
                worker.base.ppid = ppid;
            }
            worker.run().await
        }
        "cron" => {
            let mut worker = WorkerCron::new(multi);
            worker.base.heartbeat = heartbeat;
            if let Some(ppid) = parent_pid {
                worker.base.ppid = ppid;
            }
            worker.run().await
        }
        // argparse-style error: an unknown worker class is a usage error
        _ => Err(OdooError::internal(format!(
            "invalid choice: {worker_class:?} (choose from 'http', 'cron')"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::cron_database_list_with;
    use odoo::config::Config;

    fn test_config() -> Config {
        let mut config = Config::default();
        config.workers = 3;
        config.limit_time_real = 120;
        config.limit_time_real_cron = -1;
        config.limit_request = 4096;
        config.max_cron_threads = 2;
        config
    }

    fn test_multi() -> PreforkServer {
        PreforkServer::new_with_config(odoo_http::router::root(), &test_config())
    }

    #[test]
    fn worker_init_reads_the_configuration() {
        let worker = Worker::new(test_multi());
        // watchdog_timeout = multi.timeout (limit_time_real)
        assert_eq!(worker.watchdog_timeout, Some(120.0));
        // request_max = multi.limit_request
        assert_eq!(worker.request_max, 4096);
        assert_eq!(worker.request_count, 0);
        assert_eq!(worker.ppid, std::process::id());
        assert_eq!(worker.pid, None);
        assert!(worker.is_alive());
        assert!(!worker.failed());
        assert_eq!(worker.class_name, "Worker");
        assert_eq!(worker.logger, "odoo.service.server.Worker");
        // watchdog_time = time.time()
        assert!((worker.watchdog_time - real_time()).abs() < 5.0);
    }

    #[test]
    fn worker_http_init_reads_the_socket_timeout_env() {
        // unset: the default of the Python source
        let getenv = |_: &str| None;
        let worker = WorkerHTTP::new_with_env(test_multi(), &getenv).unwrap();
        assert_eq!(worker.sock_timeout, 2.0);
        assert_eq!(worker.base.class_name, "WorkerHTTP");
        assert_eq!(worker.base.logger, "odoo.service.server.WorkerHTTP");
        assert_eq!(worker.base.watchdog_timeout, Some(120.0));
        // the ODOO_HTTP_SOCKET_TIMEOUT override
        let getenv = |_: &str| Some("30".to_string());
        let worker = WorkerHTTP::new_with_env(test_multi(), &getenv).unwrap();
        assert_eq!(worker.sock_timeout, 30.0);
        // an empty value is falsy in Python: the default applies
        let getenv = |_: &str| Some(String::new());
        let worker = WorkerHTTP::new_with_env(test_multi(), &getenv).unwrap();
        assert_eq!(worker.sock_timeout, 2.0);
        // a non-numeric value is the float() ValueError of the Python source
        let getenv = |_: &str| Some("abc".to_string());
        assert!(WorkerHTTP::new_with_env(test_multi(), &getenv).is_err());
    }

    #[test]
    fn worker_cron_init_uses_the_cron_timeout() {
        // Use a distinct value for CRON Worker
        let mut config = test_config();
        config.limit_time_real_cron = 30;
        let worker = WorkerCron::new(PreforkServer::new_with_config(odoo_http::router::root(), &config));
        assert_eq!(worker.base.watchdog_timeout, Some(30.0));
        assert_eq!(worker.base.class_name, "WorkerCron");
        assert_eq!(worker.base.logger, "odoo.service.server.WorkerCron");
        assert!(worker.db_queue.is_empty());
        assert_eq!(worker.db_count, 0);
        assert!(worker.dbcursor.is_none());

        // limit_time_real_cron == 0: falsy in Python -> None
        let mut config = test_config();
        config.limit_time_real_cron = 0;
        let worker = WorkerCron::new(PreforkServer::new_with_config(odoo_http::router::root(), &config));
        assert_eq!(worker.base.watchdog_timeout, None);
    }

    #[test]
    fn signal_handlers_drive_the_alive_failed_state_machine() {
        // signal_handler: alive = False
        let worker = Worker::new(test_multi());
        assert!(worker.is_alive());
        worker.signal_handler(Signal::SigInt);
        assert!(!worker.is_alive());
        assert!(!worker.failed());
        // the wakeup pipe was pinged (the set_wakeup_fd byte of the Python source)
        assert!(worker.eintr_pipe.has_pending());
        empty_pipe(&worker.eintr_pipe);
        assert!(!worker.eintr_pipe.has_pending());

        // signal_time_expired_handler: the CPU-time-limit raise is recorded,
        // alive untouched (We dont suicide in such case)
        let worker = Worker::new(test_multi());
        worker.signal_time_expired_handler();
        assert!(worker.failed());
        assert!(worker.is_alive());
        assert!(worker.eintr_pipe.has_pending());

        // the shared forms used by the signal tasks agree with the methods
        let worker = Worker::new(test_multi());
        Worker::handle_signal(&worker.alive, &worker.eintr_pipe);
        assert!(!worker.is_alive());
        Worker::handle_time_expired(&worker.failed, &worker.eintr_pipe);
        assert!(worker.failed());
    }

    #[test]
    fn check_limits_rules() {
        // The test drives the global configuration the way check_limits reads
        // it, and disables the rlimit of set_limit_memory_hard (which the
        // port cannot set yet: no rlimit API).
        let previous = config::config().as_ref().clone();
        config::update_config(|c| {
            c.limit_memory_soft = 2048 * 1024 * 1024;
            c.limit_memory_hard = 0;
        });

        // a fresh worker with budget left: alive
        let worker = Worker::new(test_multi());
        worker.check_limits_with(false, 0);
        assert!(worker.is_alive());

        // If our parent changed suicide
        let worker = Worker::new(test_multi());
        worker.check_limits_with(true, 0);
        assert!(!worker.is_alive());

        // check for lifetime: the request budget is exhausted
        let mut worker = Worker::new(test_multi());
        worker.request_count = worker.request_max;
        worker.check_limits_with(false, 0);
        assert!(!worker.is_alive());

        // Reset the worker if it consumes too much memory (commit suicide
        // after the request)
        let worker = Worker::new(test_multi());
        worker.check_limits_with(false, 2048u64 * 1024 * 1024 + 1);
        assert!(!worker.is_alive());

        // ... and stays alive below the limit
        let worker = Worker::new(test_multi());
        worker.check_limits_with(false, 1024);
        assert!(worker.is_alive());

        // WorkerCron.check_limits: the max age of the cron worker
        config::update_config(|c| c.limit_time_worker_cron = 3600);
        let mut worker = WorkerCron::new(test_multi());
        worker.check_limits_with(false, 0);
        assert!(worker.base.is_alive());
        // past limit_time_worker_cron
        worker.alive_time -= Duration::from_secs(3601);
        worker.check_limits_with(false, 0);
        assert!(!worker.base.is_alive());
        // limit_time_worker_cron == 0 disables the max age
        config::update_config(|c| c.limit_time_worker_cron = 0);
        let mut worker = WorkerCron::new(test_multi());
        worker.alive_time -= Duration::from_secs(3601);
        worker.check_limits_with(false, 0);
        assert!(worker.base.is_alive());

        config::update_config(|c| *c = previous);
    }

    #[test]
    fn queue_databases_notified_first() {
        let db_names = OrderedSet::new(vec![
            "db1".to_string(),
            "db2".to_string(),
            "db3".to_string(),
            "db4".to_string(),
        ]);
        let notified =
            OrderedSet::new(vec!["db3".to_string(), "db9".to_string(), "db1".to_string()]);
        let queue = queue_databases(&db_names, &notified);
        // the notified databases that are listed come first (notification
        // order), the rest follows (list order); an unknown notified
        // database is dropped
        assert_eq!(
            queue.into_iter().collect::<Vec<_>>(),
            vec!["db3".to_string(), "db1".to_string(), "db2".to_string(), "db4".to_string()]
        );

        // no notification: the plain database list
        let queue = queue_databases(&db_names, &OrderedSet::new(Vec::<String>::new()));
        assert_eq!(
            queue.into_iter().collect::<Vec<_>>(),
            vec!["db1".to_string(), "db2".to_string(), "db3".to_string(), "db4".to_string()]
        );
    }

    #[tokio::test]
    async fn process_work_queue_uses_the_cron_database_list() {
        // cron_database_list() with db_name set: list_dbs is not called (the
        // closure only builds its future, awaiting it would panic)
        let listed = cron_database_list_with(
            Some(vec!["db1".to_string(), "db2".to_string()]),
            || Box::pin(async {
                panic!("list_dbs must not be called when db_name is set")
            }),
        )
        .await
        .unwrap();
        let db_names = OrderedSet::new(listed);
        let notified = OrderedSet::new(vec!["db2".to_string()]);
        let queue = queue_databases(&db_names, &notified);
        assert_eq!(
            queue.into_iter().collect::<Vec<_>>(),
            vec!["db2".to_string(), "db1".to_string()]
        );
    }

    #[test]
    fn chorus_interval_matches_the_python_arithmetic() {
        // SLEEP_INTERVAL + self.pid % 10  # chorus effect
        let (interval, stagger) = chorus_intervals(1004);
        assert_eq!(interval, SLEEP_INTERVAL + 4.0);
        assert_eq!(stagger, 10.04 % 0.1);
        // pid % 10 wraps
        let (interval, _) = chorus_intervals(1009);
        assert_eq!(interval, SLEEP_INTERVAL + 9.0);
        // 1000 / 100 == 10, no stagger left over modulo .1
        let (interval, stagger) = chorus_intervals(1000);
        assert_eq!(interval, SLEEP_INTERVAL);
        assert_eq!(stagger, 10.0 % 0.1);
    }
}
