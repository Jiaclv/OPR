//! Port of `odoo/service/server.py` lines 773–1145 (unit service-server):
//! `PreforkServer`, the multiprocess server inspired by (g)unicorn.
//!
//! The Python source forks its workers (`os.fork()`) and the `Worker`,
//! `WorkerHTTP` and `WorkerCron` classes of lines 1148–1411 (unit
//! service-threaded) run the child side. The port re-executes the server
//! binary instead (no `fork` in Rust), so the parent keeps a
//! [`WorkerHandle`] per worker — the stand-in for the `Worker` objects, with
//! exactly the fields `PreforkServer` itself reads and writes. The child
//! entry point (`--worker=<http|cron>`) has to be added to the cli
//! (units cli-base/cli-server) and the workers to unit service-threaded
//! before [`PreforkServer::worker_spawn`] can really spawn.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use indexmap::IndexMap;
use tokio::sync::mpsc;

use odoo::config::{self, Config};
use odoo::prelude::*;
use odoo_tools::misc::{dumpstacks, real_time};

use super::{
    empty_pipe, pipe_new, pipe_ping, preload_registries, server_phoenix, set_server_phoenix, App,
    CommonServer, Signal, SignalPipe, StopSignal,
};

/// `_logger.getChild(self.__class__.__name__)`.
const LOGGER: &str = "odoo.service.server.PreforkServer";

/// `log_ormcache_stats(sig)` (`odoo/orm/cache.py`): the odoo-orm snapshot of
/// this unit predates `odoo_orm::cache::log_ormcache_stats`, so the call goes
/// through this seam; the integrator replaces the body with the real call.
fn log_ormcache_stats() {
    todo!("TODO(port): service/server.py:967 uses orm.cache.log_ormcache_stats — missing from \
           the odoo-orm shim snapshot of this unit (unit orm-core)");
}

/// The `except` arms of the main loop: `Stop` is the Python
/// `KeyboardInterrupt`, `Failed` any other exception.
enum LoopError {
    Stop,
    Failed(OdooError),
}

impl From<StopSignal> for LoopError {
    fn from(_: StopSignal) -> Self {
        LoopError::Stop
    }
}

impl From<OdooError> for LoopError {
    fn from(exc: OdooError) -> Self {
        LoopError::Failed(exc)
    }
}

/// The worker classes of the Python source (`WorkerHTTP`, `WorkerCron` of
/// lines 1148+): they live in unit service-threaded, so [`PreforkServer::
/// worker_spawn`] carries the kind until the units are integrated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerClass {
    /// `WorkerHTTP`: HTTP request workers.
    Http,
    /// `WorkerCron`: cron workers.
    Cron,
}

/// The parent-side state of one worker process.
///
/// This is the port's stand-in for the `Worker` objects of the Python source
/// (server.py:1148+, unit service-threaded): only what `PreforkServer`
/// itself reads and writes. The integrator replaces it with the real worker
/// type.
pub struct WorkerHandle {
    /// `worker.pid`.
    pub pid: u32,
    /// The child process (`os.fork()` in Python; the port re-executes the
    /// server binary) — `None` when the worker is not a child of this
    /// process.
    pub child: Option<std::process::Child>,
    /// `watchdog_time`: the last ping of the worker (`time.time()`).
    pub watchdog_time: f64,
    /// `watchdog_timeout`: `None` when no watchdog is desired.
    pub watchdog_timeout: Option<f64>,
    /// `watchdog_pipe`: the worker's heartbeat pipe.
    pub watchdog_pipe: SignalPipe,
    /// `worker.__class__.__name__` (`WorkerHTTP` / `WorkerCron`), for the
    /// logs.
    pub class_name: &'static str,
}

impl WorkerHandle {
    /// `Worker.__init__(multi)`: what the parent keeps of a worker.
    pub fn new(pid: u32, watchdog_timeout: Option<f64>, class_name: &'static str) -> WorkerHandle {
        WorkerHandle {
            pid,
            child: None,
            watchdog_time: real_time(),
            watchdog_timeout,
            watchdog_pipe: pipe_new(),
            class_name,
        }
    }

    /// `Worker.close()`: release the worker's pipes (no fds in the port).
    pub fn close(&self) {
        empty_pipe(&self.watchdog_pipe);
    }
}

/// `PreforkServer`: Multiprocessing inspired by (g)unicorn.
///
/// PreforkServer (aka Multicorn) currently uses accept(2) as dispatching
/// method between workers but we plan to replace it by a more intelligent
/// dispatcher to will parse the first HTTP request line.
pub struct PreforkServer {
    /// The fields of `CommonServer` (`app`, `interface`, `port`, `pid`).
    pub base: CommonServer,
    // config
    /// `config['workers']`.
    pub population: i64,
    /// `config['limit_time_real']` (seconds).
    pub timeout: f64,
    /// `config['limit_request']`.
    pub limit_request: i64,
    /// `config['limit_time_real_cron'] or None` (`-1` means `timeout`).
    pub cron_timeout: Option<f64>,
    // working vars
    /// `beat`: the timeout of the main loop's `select()` (seconds).
    pub beat: f64,
    /// The listening http socket, created by [`PreforkServer::start`].
    pub socket: Option<tokio::net::TcpListener>,
    /// `workers_http`: the http workers, by pid.
    pub workers_http: HashMap<u32, WorkerHandle>,
    /// `workers_cron`: the cron workers, by pid.
    pub workers_cron: HashMap<u32, WorkerHandle>,
    /// `workers`: every worker, by pid.
    pub workers: HashMap<u32, WorkerHandle>,
    /// `generation`: incremented at each worker spawn.
    pub generation: u64,
    /// `queue`: the signals received since the last beat.
    pub queue: VecDeque<Signal>,
    /// `servers_gevent`: the gevent server subprocesses, by pid (`Popen`).
    pub servers_gevent: HashMap<u32, std::process::Child>,
    /// `pipe`: the wakeup pipe, written by [`PreforkServer::signal_handler`].
    pub pipe: Option<SignalPipe>,
    /// The signals received by the tokio streams. The Python source calls
    /// `signal_handler` from the OS handler; the port forwards the streams
    /// through this channel and the main loop delivers the signals.
    signal_rx: Option<mpsc::UnboundedReceiver<Signal>>,
}

impl PreforkServer {
    /// `PreforkServer(app)`.
    pub fn new(app: App) -> PreforkServer {
        PreforkServer::new_with_config(app, &config::config())
    }

    /// [`PreforkServer::new`] on an explicit configuration (the tests).
    pub fn new_with_config(app: App, config: &Config) -> PreforkServer {
        // config
        let population = config.workers;
        let timeout = config.limit_time_real as f64;
        let limit_request = config.limit_request;
        let cron_timeout = match config.limit_time_real_cron {
            // config['limit_time_real_cron'] or None
            0 => None,
            -1 => Some(timeout),
            seconds => Some(seconds as f64),
        };
        PreforkServer {
            base: CommonServer::new_with_config(app, config),
            population,
            timeout,
            limit_request,
            cron_timeout,
            // working vars
            beat: 4.0,
            socket: None,
            workers_http: HashMap::new(),
            workers_cron: HashMap::new(),
            workers: HashMap::new(),
            generation: 0,
            queue: VecDeque::new(),
            servers_gevent: HashMap::new(),
            pipe: None,
            signal_rx: None,
        }
    }

    /// `signal_handler(sig, frame)`: queue the signal and ping the wakeup
    /// pipe. The Python source runs this in the OS signal context; the port
    /// delivers each signal received by the tokio streams from the main loop
    /// ([`PreforkServer::run`]).
    pub fn signal_handler(&mut self, sig: Signal) {
        if self.queue.len() < 5 || sig == Signal::SigChld {
            self.queue.push_back(sig);
            if let Some(pipe) = self.pipe.as_ref() {
                pipe_ping(pipe);
            }
        } else {
            log::warn!(target: LOGGER, "Dropping signal: {}", sig);
        }
    }

    /// `worker_spawn(klass, workers_registry)`: spawn a new worker process.
    ///
    /// The `workers_registry` argument of the Python source is always one of
    /// `self.workers_http` / `self.workers_cron`, so the port picks it from
    /// `klass` (a `&mut self` and a `&mut self.workers_http` cannot coexist
    /// in Rust).
    pub fn worker_spawn(&mut self, klass: WorkerClass) -> OdooResult<()> {
        // the registry the worker is registered in (`workers_registry`)
        let _workers_registry = match klass {
            WorkerClass::Http => &mut self.workers_http,
            WorkerClass::Cron => &mut self.workers_cron,
        };
        self.generation += 1;
        // Python: worker = klass(self); pid = os.fork(); the child runs
        // worker.run() in this image, the parent registers it. The port
        // re-executes the server binary with `--worker=<http|cron>` (a hidden
        // entry point of the odoo cli that builds the Worker of unit
        // service-threaded and runs it): without that entry point a spawned
        // child would run the whole server again, so the spawn stays pending.
        todo!("TODO(port): service/server.py:808 os.fork() + worker.run() for {klass:?}: needs \
               the worker entry point of the cli (units cli-base/cli-server) and the Worker \
               classes (unit service-threaded)");
    }

    /// `gevent_spawn()`: start a gevent server subprocess
    /// (`odoo-bin gevent ...`).
    pub fn gevent_spawn(&mut self) -> OdooResult<()> {
        // gevent is dropped in the port (tokio): there is no gevent server
        // process to spawn.
        todo!("TODO(port): service/server.py:827 gevent mode is dropped (tokio); \
               gevent_spawn has no equivalent");
    }

    /// `worker_pop(pid)`: unregister a worker.
    pub fn worker_pop(&mut self, pid: u32) {
        if self.servers_gevent.contains_key(&pid) {
            log::debug!(target: LOGGER, "gevent worker ({}) unregistered", pid);
            self.servers_gevent.remove(&pid);
        }
        if let Some(worker) = self.workers.remove(&pid) {
            log::debug!(target: LOGGER, "worker ({}) unregistered", pid);
            // try: ... u.close() except OSError: return — the pops and the
            // pipe release cannot fail here (no fds in the port)
            self.workers_http.remove(&pid);
            self.workers_cron.remove(&pid);
            worker.close();
        }
    }

    /// `worker_kill(pid, sig)`: send a signal to a worker process.
    ///
    /// `os.kill(pid, sig)`: the child handle of the port hard-kills
    /// (`Child::kill` — SIGKILL on unix, TerminateProcess on Windows); the
    /// graceful signals have no std/tokio API, and a pid we do not own is the
    /// `ESRCH` of the Python source (the worker is popped).
    pub fn worker_kill(&mut self, pid: u32, sig: Signal) -> OdooResult<()> {
        let child = match self.servers_gevent.get_mut(&pid) {
            Some(child) => Some(child),
            None => self.workers.get_mut(&pid).and_then(|worker| worker.child.as_mut()),
        };
        match (sig, child) {
            (Signal::SigKill, Some(child)) => {
                let _ = child.kill();
                // if sig == signal.SIGKILL: self.worker_pop(pid)
                self.worker_pop(pid);
            }
            (_, Some(_)) => {
                todo!("TODO(port): service/server.py:849 os.kill(pid, {sig}): graceful signals \
                       need a process-signal API (libc/signal-hook)");
            }
            // except OSError as e: if e.errno == errno.ESRCH: self.worker_pop(pid)
            (_, None) => self.worker_pop(pid),
        }
        Ok(())
    }

    /// `process_signals()`: handle the queued signals.
    /// `Err(StopSignal)` is the Python `KeyboardInterrupt` (SIGINT/SIGTERM,
    /// and SIGHUP which sets `server_phoenix`).
    pub fn process_signals(&mut self) -> Result<(), StopSignal> {
        while let Some(sig) = self.queue.pop_front() {
            match sig {
                Signal::SigInt | Signal::SigTerm => return Err(StopSignal),
                Signal::SigHup => {
                    // restart on kill -HUP
                    set_server_phoenix(true);
                    return Err(StopSignal);
                }
                Signal::SigQuit => {
                    // dump stacks on kill -3
                    dumpstacks();
                }
                Signal::SigUsr1 | Signal::SigUsr2 => {
                    // log ormcache stats on kill -SIGUSR1 or kill -SIGUSR2
                    log_ormcache_stats();
                }
                Signal::SigTtin => {
                    // increase number of workers
                    self.population += 1;
                }
                Signal::SigTtou => {
                    // decrease number of workers
                    self.population -= 1;
                }
                // SIGCHLD is queued to wake the loop up, nothing to do here
                Signal::SigChld | Signal::SigKill => {}
            }
        }
        Ok(())
    }

    /// `process_zombie()`: reap dead workers.
    ///
    /// `os.waitpid(-1, os.WNOHANG)`: the port polls the children it spawned
    /// itself (the `ECHILD` break is the no-children case). An exit code of
    /// 3 is the dead-worker sentinel of the Python source.
    pub fn process_zombie(&mut self) -> OdooResult<()> {
        // reap dead workers
        let pids: Vec<u32> = self
            .workers
            .keys()
            .copied()
            .chain(self.servers_gevent.keys().copied())
            .collect();
        for pid in pids {
            let status = if let Some(child) = self.servers_gevent.get_mut(&pid) {
                child.try_wait()?
            } else if let Some(worker) = self.workers.get_mut(&pid) {
                match worker.child.as_mut() {
                    Some(child) => child.try_wait()?,
                    None => None,
                }
            } else {
                None
            };
            if let Some(status) = status {
                // if (status >> 8) == 3: the worker exited with code 3
                if status.code() == Some(3) {
                    let msg = format!("Worker ({}): dead", pid);
                    log::error!(target: LOGGER, "{}", msg);
                    return Err(OdooError::internal(msg));
                }
                self.worker_pop(pid);
            }
        }
        Ok(())
    }

    /// `process_timeout()`: kill the workers whose watchdog expired
    /// (`SIGQUIT` to dump the stacks, then `SIGKILL`).
    pub async fn process_timeout(&mut self) -> OdooResult<()> {
        let now = real_time();
        let expired: Vec<(u32, f64, &'static str)> = self
            .workers
            .iter()
            .filter_map(|(pid, worker)| {
                worker
                    .watchdog_timeout
                    .filter(|timeout| now - worker.watchdog_time >= *timeout)
                    .map(|timeout| (*pid, timeout, worker.class_name))
            })
            .collect();
        for (pid, watchdog_timeout, class_name) in expired {
            log::error!(target: LOGGER, "{} ({}) timeout after {}s", class_name, pid, watchdog_timeout);
            self.worker_kill(pid, Signal::SigQuit)?; // dump stack
            tokio::time::sleep(Duration::from_millis(100)).await;
            self.worker_kill(pid, Signal::SigKill)?;
        }
        Ok(())
    }

    /// `process_spawn()`: keep the worker population at the configured size.
    pub async fn process_spawn(&mut self) -> OdooResult<()> {
        // Before spawning any process, check the registry signaling
        let mut registries: IndexMap<String, Arc<odoo_orm::registry::Registry>> =
            odoo_orm::registry::Registry::all().into_iter().collect();

        let config = odoo::config::config();
        if config.http_enable {
            while (self.workers_http.len() as i64) < self.population {
                check_registries(&mut registries).await;
                self.worker_spawn(WorkerClass::Http)?;
            }
            while (self.servers_gevent.len() as i64) < config.gevent_workers {
                check_registries(&mut registries).await;
                self.gevent_spawn()?;
            }
        }
        while (self.workers_cron.len() as i64) < config.max_cron_threads {
            check_registries(&mut registries).await;
            self.worker_spawn(WorkerClass::Cron)?;
        }
        Ok(())
    }

    /// `sleep()`: wait for the wakeup pipe of a worker or for the signal
    /// pipe, at most `beat` seconds (`select.select(fd_in, [], [], beat)`).
    ///
    /// The `EINTR` dance of the Python source is dropped: tokio has no
    /// interrupted syscalls.
    pub async fn sleep(&mut self) {
        let beat = Duration::from_secs_f64(self.beat);
        // check for ping or internal wakeups: a pipe with pending pings is
        // already readable, `select` would report it immediately
        let mut anything_ready = self.workers.values().any(|worker| worker.watchdog_pipe.has_pending());
        if let Some(pipe) = self.pipe.as_ref() {
            anything_ready = anything_ready || pipe.has_pending();
        }
        if !anything_ready {
            // map of pipe -> worker (fd_in = worker pipes + self.pipe[0]),
            // plus the signal channel that stands in for the OS handler
            let mut waiters: Vec<Pin<Box<dyn Future<Output = ()> + '_>>> = Vec::new();
            for worker in self.workers.values() {
                let pipe = &worker.watchdog_pipe;
                waiters.push(Box::pin(async move { pipe.wait().await }));
            }
            if let Some(pipe) = self.pipe.as_ref() {
                waiters.push(Box::pin(async move { pipe.wait().await }));
            }
            if let Some(rx) = self.signal_rx.as_mut() {
                waiters.push(Box::pin(async move {
                    rx.recv().await;
                }));
            }
            if waiters.is_empty() {
                // an empty select still waits the beat
                tokio::time::sleep(beat).await;
            } else {
                let _ = tokio::time::timeout(beat, futures::future::select_all(waiters)).await;
            }
        }
        // update worker watchdogs: every pipe with a pending ping was in
        // ready[0] — fds[fd].watchdog_time = time.time(); empty_pipe(fd)
        let now = real_time();
        for worker in self.workers.values_mut() {
            if worker.watchdog_pipe.has_pending() {
                worker.watchdog_time = now;
                empty_pipe(&worker.watchdog_pipe);
            }
        }
        if let Some(pipe) = self.pipe.as_ref() {
            // the wakeup pipe is in fd_in too
            empty_pipe(pipe);
        }
    }

    /// `socket.socket(fileno=int(os.environ['ODOO_HTTP_SOCKET_FD']))`: adopt
    /// the listening socket of the previous server process (a reload).
    #[cfg(unix)]
    fn listener_from_env(fd: &str) -> OdooResult<tokio::net::TcpListener> {
        let fileno: i32 = fd.trim().parse().map_err(|_| {
            OdooError::internal(format!("ODOO_HTTP_SOCKET_FD={:?} is not a file descriptor", fd))
        })?;
        PreforkServer::listener_from_fileno(fileno)
    }

    #[cfg(not(unix))]
    fn listener_from_env(_fd: &str) -> OdooResult<tokio::net::TcpListener> {
        todo!("TODO(port): service/server.py:973 socket.socket(fileno=...): fd passing needs \
               the unix fd API");
    }

    /// `socket.fromfd(SD_LISTEN_FDS_START, AF_INET, SOCK_STREAM)`.
    #[cfg(unix)]
    fn listener_from_socket_activation() -> OdooResult<tokio::net::TcpListener> {
        const SD_LISTEN_FDS_START: i32 = 3;
        PreforkServer::listener_from_fileno(SD_LISTEN_FDS_START)
    }

    #[cfg(not(unix))]
    fn listener_from_socket_activation() -> OdooResult<tokio::net::TcpListener> {
        todo!("TODO(port): service/server.py:977 socket activation passes the listening fd 3 \
               (unix only)");
    }

    /// Own a raw listening fd (`socket.socket(fileno=...)`): the port takes
    /// ownership of the fd and hands it to tokio.
    #[cfg(unix)]
    fn listener_from_fileno(fileno: i32) -> OdooResult<tokio::net::TcpListener> {
        use std::os::unix::io::FromRawFd;
        // SAFETY: the fd comes from the environment (a reload) or from the
        // socket-activation protocol; from here on the port owns it.
        let listener = unsafe { std::net::TcpListener::from_raw_fd(fileno) };
        listener.set_nonblocking(true)?;
        Ok(tokio::net::TcpListener::from_std(listener)?)
    }

    /// Register the unix signal streams: the queued signals are forwarded to
    /// [`PreforkServer::signal_handler`] through `tx`; SIGQUIT dumps the
    /// stacks and SIGUSR1/2 log the ormcache stats, exactly like the direct
    /// handlers of the Python source.
    #[cfg(unix)]
    fn register_unix_signals(tx: mpsc::UnboundedSender<Signal>) {
        use tokio::signal::unix::{signal, SignalKind};
        for (kind, sig) in [
            (SignalKind::interrupt(), Signal::SigInt),
            (SignalKind::terminate(), Signal::SigTerm),
            (SignalKind::hangup(), Signal::SigHup),
            (SignalKind::child_changed(), Signal::SigChld),
            (SignalKind::keyboard_signal(), Signal::SigTtin),
            (SignalKind::keyboard_stop(), Signal::SigTtou),
        ] {
            let tx = tx.clone();
            tokio::spawn(async move {
                if let Ok(mut stream) = signal(kind) {
                    while stream.recv().await.is_some() {
                        let _ = tx.send(sig);
                    }
                }
            });
        }
        // signal.signal(signal.SIGQUIT, dumpstacks)
        tokio::spawn(async {
            if let Ok(mut stream) = signal(SignalKind::quit()) {
                while stream.recv().await.is_some() {
                    dumpstacks();
                }
            }
        });
        // signal.signal(signal.SIGUSR1, log_ormcache_stats)
        tokio::spawn(async {
            if let Ok(mut stream) = signal(SignalKind::user_defined1()) {
                while stream.recv().await.is_some() {
                    log_ormcache_stats();
                }
            }
        });
        // signal.signal(signal.SIGUSR2, log_ormcache_stats)
        tokio::spawn(async {
            if let Ok(mut stream) = signal(SignalKind::user_defined2()) {
                while stream.recv().await.is_some() {
                    log_ormcache_stats();
                }
            }
        });
    }

    /// `start()`: create the wakeup pipe, set the signal handlers and open
    /// the listening socket.
    pub async fn start(&mut self) -> OdooResult<()> {
        // wakeup pipe: python doesn't throw EINTR when a syscall is
        // interrupted by a signal simulating a pseudo SA_RESTART. We write to
        // a pipe in the signal handler to overcome this behaviour
        self.pipe = Some(pipe_new());
        // set signal handlers — the tokio streams forward the signals to
        // `signal_handler` through a channel
        let (tx, rx) = mpsc::unbounded_channel();
        self.signal_rx = Some(rx);
        #[cfg(unix)]
        PreforkServer::register_unix_signals(tx);
        #[cfg(windows)]
        {
            // Only the console events reach a Rust server on Windows:
            // Ctrl-C (SIGINT) and Ctrl-Close (SIGTERM). The other handlers of
            // the Python source (SIGHUP, SIGCHLD, SIGTTIN, SIGTTOU, SIGQUIT,
            // SIGUSR1/2) have no console equivalent to register.
            let tx_ctrl_c = tx.clone();
            tokio::spawn(async move {
                if let Ok(()) = tokio::signal::ctrl_c().await {
                    let _ = tx_ctrl_c.send(Signal::SigInt);
                }
            });
            let tx_close = tx.clone();
            tokio::spawn(async move {
                if let Ok(mut ctrl_close) = tokio::signal::windows::ctrl_close() {
                    while ctrl_close.recv().await.is_some() {
                        let _ = tx_close.send(Signal::SigTerm);
                    }
                }
            });
        }

        let config = odoo::config::config();
        if config.http_enable {
            if let Ok(fd_var) = std::env::var("ODOO_HTTP_SOCKET_FD") {
                // reload: adopt the listening socket of the previous server
                // os.environ.pop('ODOO_HTTP_SOCKET_FD')
                std::env::remove_var("ODOO_HTTP_SOCKET_FD");
                self.socket = Some(PreforkServer::listener_from_env(&fd_var)?);
            } else if config.http_socket_activation() {
                // socket activation
                self.socket = Some(PreforkServer::listener_from_socket_activation()?);
            } else {
                // default: socket.create_server((interface, port), family,
                // backlog=8 * population, dualstack_ipv6) — the port binds
                // through tokio: the backlog and the explicit AF_INET6 /
                // dualstack selection are the listener defaults
                let port = u16::try_from(self.base.port)
                    .map_err(|_| OdooError::internal(format!("invalid http_port {}", self.base.port)))?;
                let listener = tokio::net::TcpListener::bind((self.base.interface.as_str(), port)).await?;
                self.socket = Some(listener);
                // if self.port == 0: self.port = config['http_port'] = ...
                if self.base.port == 0 {
                    let port = self
                        .socket
                        .as_ref()
                        .expect("the socket was just bound")
                        .local_addr()?
                        .port() as i64;
                    self.base.port = port;
                    odoo::config::update_config(|c| c.http_port = port);
                }
            }

            if config.http_socket_activation() {
                log::info!("HTTP service running through socket activation");
            } else {
                // host, port, *_ = self.socket.getsockname()
                let addr = self.socket.as_ref().expect("the socket was just bound").local_addr()?;
                let mut host = addr.ip().to_string();
                if host == "::" {
                    host = "*".to_string(); // dual stack
                } else if host.contains(':') {
                    host = format!("[{}]", host);
                }
                log::info!("HTTP service running on {}:{}", host, addr.port());
            }
        }
        Ok(())
    }

    /// `fork_and_reload()`: reload the server — fork a child that handles the
    /// old server shutdown and re-exec the parent with the listening socket
    /// fd in `ODOO_HTTP_SOCKET_FD`. Returns the time the reload took (the
    /// respawn time of the gevent servers), `0.0` on a timed-out child.
    pub async fn fork_and_reload(&mut self) -> OdooResult<f64> {
        log::info!(target: LOGGER, "Reloading server");
        // os.fork(); the parent clears FD_CLOEXEC on the listening socket fd,
        // exports ODOO_HTTP_SOCKET_FD / ODOO_READY_SIGHUP_PID and re-execs;
        // the child waits for the SIGHUP of the new server. The fd passing
        // needs the unix fd API (clearing CLOEXEC) and a shutdown-wait child
        // entry point.
        todo!("TODO(port): service/server.py:1000 fork_and_reload: needs fd passing (clear \
               FD_CLOEXEC on the listening socket, unix) and a shutdown-wait child entry point");
    }

    /// `stop_workers_gracefully(respawn_time=0)`: signal the workers to
    /// finish their current workload, then wait for them.
    pub async fn stop_workers_gracefully(&mut self, respawn_time: f64) -> OdooResult<()> {
        log::info!(target: LOGGER, "Stopping workers gracefully");

        // Signal workers to finish their current workload then stop
        for pid in self.workers.keys().copied().collect::<Vec<_>>() {
            self.worker_kill(pid, Signal::SigInt)?;
        }

        // False if server reload, cannot reap children -> use psutil
        let is_main_server = self.base.pid == std::process::id();
        if !is_main_server {
            // psutil.Process(pid).is_running() for the workers of the previous
            // server image: no process enumeration without psutil.
            todo!("TODO(port): service/server.py:1050 psutil.Process(pid).is_running(): needs a \
                   process-metrics crate (sysinfo / windows-sys)");
        }

        if !self.servers_gevent.is_empty() {
            if respawn_time != 0.0 {
                // gevent servers take a bit longer to start so sleep a bit as
                // a best effort to avoid downtime
                tokio::time::sleep(Duration::from_secs_f64(respawn_time + 1.0)).await;
            }
            for pid in self.servers_gevent.keys().copied().collect::<Vec<_>>() {
                self.worker_kill(pid, Signal::SigInt)?;
            }
        }

        let timeout_gevent = real_time() + odoo::config::config().limit_time_real as f64;

        self.beat = 0.1;
        while !self.workers.is_empty() || !self.servers_gevent.is_empty() {
            // try: self.process_signals() except KeyboardInterrupt: forced shutdown
            if self.process_signals().is_err() {
                log::info!(target: LOGGER, "Forced shutdown.");
                break;
            }

            if is_main_server {
                self.process_zombie()?;
            }

            self.sleep().await;
            self.process_timeout().await?;
            if !self.servers_gevent.is_empty() && real_time() > timeout_gevent {
                for pid in self.servers_gevent.keys().copied().collect::<Vec<_>>() {
                    self.worker_kill(pid, Signal::SigKill)?;
                }
            }
        }
        Ok(())
    }

    /// `stop(graceful=True)`.
    pub async fn stop(&mut self, graceful: bool) -> OdooResult<()> {
        if server_phoenix() {
            // PreforkServer reloads gracefully, disable outdated mechanism
            set_server_phoenix(false);

            let respawn_time = self.fork_and_reload().await?;
            self.stop_workers_gracefully(respawn_time).await?;

            log::info!(target: LOGGER, "Old server stopped");
            return Ok(());
        }

        // if self.socket: self.socket.close() — the listener closes on drop
        self.socket = None;
        if graceful {
            self.base.stop();
            self.stop_workers_gracefully(0.0).await?;
        } else {
            log::info!(target: LOGGER, "Stopping forcefully");
        }

        for pid in self.servers_gevent.keys().copied().collect::<Vec<_>>() {
            self.worker_kill(pid, Signal::SigKill)?;
        }
        for pid in self.workers.keys().copied().collect::<Vec<_>>() {
            self.worker_kill(pid, Signal::SigTerm)?;
        }
        Ok(())
    }

    /// `run(preload, stop)`: the multiprocess beat — signal, reap, timeout,
    /// spawn, sleep.
    pub async fn run(&mut self, preload: &[String], stop: bool) -> OdooResult<i32> {
        self.start().await?;

        let rc = preload_registries(preload).await?;

        if stop {
            self.stop(true).await?;
            return Ok(rc);
        }

        // Empty the cursor pool, we dont want them to be shared among forked
        // workers.
        odoo::sql_db::close_all().await;

        // ODOO_READY_SIGHUP_PID: wake the child of a reload (fork_and_reload)
        // now that the new server started
        if let Ok(pid) = std::env::var("ODOO_READY_SIGHUP_PID") {
            std::env::remove_var("ODOO_READY_SIGHUP_PID");
            let _ = pid;
            todo!("TODO(port): service/server.py:1123 os.kill(int(ODOO_READY_SIGHUP_PID), SIGHUP): \
                   needs a process-signal API (libc/signal-hook)");
        }

        log::debug!(target: LOGGER, "starting");
        loop {
            // one iteration of `while True:`: deliver the signals received by
            // the tokio streams (the Python source runs `signal_handler` in
            // the OS handler), then process them
            while let Some(sig) = self.signal_rx.as_mut().and_then(|rx| rx.try_recv().ok()) {
                self.signal_handler(sig);
            }
            let beat = async {
                self.process_signals().map_err(LoopError::from)?;
                self.process_zombie().map_err(LoopError::from)?;
                self.process_timeout().await.map_err(LoopError::from)?;
                self.process_spawn().await.map_err(LoopError::from)?;
                self.sleep().await;
                Ok::<(), LoopError>(())
            };
            match beat.await {
                Ok(()) => {}
                Err(LoopError::Stop) => {
                    log::debug!(target: LOGGER, "Multiprocess clean stop");
                    self.stop(true).await?;
                    break;
                }
                Err(LoopError::Failed(exc)) => {
                    log::error!(target: LOGGER, "Uncaught error in main loop, exiting... {}", exc);
                    self.stop(false).await?;
                    return Ok(-1);
                }
            }
        }

        Ok(rc)
    }
}

/// The `check_registries` closure of `process_spawn`: touch every registry
/// once (a signaling check through an `Environment`), then close all the
/// cursors. The snapshot is consumed by the first call — "check the
/// registries on the first call only!".
async fn check_registries(registries: &mut IndexMap<String, Arc<odoo_orm::registry::Registry>>) {
    if registries.is_empty() {
        return;
    }
    for (db_name, registry) in std::mem::take(registries) {
        // check signaling by instantiating an environment
        let check = async {
            let cr = registry.cursor(false).await?;
            odoo_orm::environments::Environment::new(
                cr,
                odoo::init::SUPERUSER_ID,
                Object::new(),
                false,
                Arc::clone(&registry),
            )?;
            Ok::<(), OdooError>(())
        };
        // except Exception: _logger.info("Continue spawning, failed to check signaling on %s.")
        if let Err(exc) = check.await {
            log::info!(
                "Continue spawning, failed to check signaling on {}. Cause: {}",
                db_name,
                exc
            );
        }
    }
    // Close all opened cursors
    odoo::sql_db::close_all().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> App {
        App(Arc::new(()))
    }

    fn test_config() -> Config {
        let mut config = Config::default();
        config.workers = 3;
        config.limit_time_real = 120;
        config.limit_time_real_cron = -1;
        config.limit_request = 4096;
        config.max_cron_threads = 2;
        config.gevent_workers = 1;
        config.http_port = 8069;
        config.http_interface = "127.0.0.1".to_string();
        config
    }

    #[test]
    fn prefork_server_takes_its_configuration_from_config() {
        let config = test_config();
        let server = PreforkServer::new_with_config(test_app(), &config);
        // config
        assert_eq!(server.population, 3);
        assert_eq!(server.timeout, 120.0);
        assert_eq!(server.limit_request, 4096);
        // limit_time_real_cron == -1: the real timeout
        assert_eq!(server.cron_timeout, Some(120.0));
        // working vars
        assert_eq!(server.beat, 4.0);
        assert!(server.socket.is_none());
        assert!(server.workers_http.is_empty());
        assert!(server.workers_cron.is_empty());
        assert!(server.workers.is_empty());
        assert_eq!(server.generation, 0);
        assert!(server.queue.is_empty());
        assert!(server.servers_gevent.is_empty());
        // the CommonServer fields
        assert_eq!(server.base.interface, "127.0.0.1");
        assert_eq!(server.base.port, 8069);
        assert_eq!(server.base.pid, std::process::id());
    }

    #[test]
    fn prefork_server_cron_timeout_variants() {
        let mut config = test_config();
        // limit_time_real_cron == 0: falsy in Python -> None
        config.limit_time_real_cron = 0;
        let server = PreforkServer::new_with_config(test_app(), &config);
        assert_eq!(server.cron_timeout, None);
        // a positive value is kept
        config.limit_time_real_cron = 30;
        let server = PreforkServer::new_with_config(test_app(), &config);
        assert_eq!(server.cron_timeout, Some(30.0));
    }

    #[test]
    fn signal_handler_queues_at_most_5_and_pings_the_pipe() {
        let mut server = PreforkServer::new_with_config(test_app(), &test_config());
        server.pipe = Some(pipe_new());
        for _ in 0..5 {
            server.signal_handler(Signal::SigTerm);
        }
        assert_eq!(server.queue.len(), 5);
        // the queue is full: the signal is dropped
        server.signal_handler(Signal::SigTerm);
        assert_eq!(server.queue.len(), 5);
        // SIGCHLD is always queued
        server.signal_handler(Signal::SigChld);
        assert_eq!(server.queue.len(), 6);
        // each handler pinged the wakeup pipe
        assert!(server.pipe.as_ref().unwrap().has_pending());
    }

    #[test]
    fn process_signals_handles_every_signal() {
        let mut server = PreforkServer::new_with_config(test_app(), &test_config());

        // SIGTTIN / SIGTTOU resize the population
        server.queue.push_back(Signal::SigTtin);
        assert!(server.process_signals().is_ok());
        assert_eq!(server.population, 4);
        server.queue.push_back(Signal::SigTtou);
        assert!(server.process_signals().is_ok());
        assert_eq!(server.population, 3);

        // SIGINT and SIGTERM are the KeyboardInterrupt of the Python source
        server.queue.push_back(Signal::SigTerm);
        assert_eq!(server.process_signals(), Err(StopSignal));

        server.queue.push_back(Signal::SigInt);
        assert_eq!(server.process_signals(), Err(StopSignal));

        // SIGHUP: restart on kill -HUP (the phoenix)
        set_server_phoenix(false);
        server.queue.push_back(Signal::SigHup);
        assert_eq!(server.process_signals(), Err(StopSignal));
        assert!(server_phoenix());
        set_server_phoenix(false);

        // SIGQUIT dumps the stacks, SIGUSR1/2 log the ormcache stats: both
        // seams are pending, so they are covered by the todo!() tests
    }

    #[tokio::test]
    async fn process_timeout_only_kills_expired_watchdogs() {
        let mut server = PreforkServer::new_with_config(test_app(), &test_config());
        // a healthy worker: the watchdog was pinged just now
        let mut healthy = WorkerHandle::new(1, Some(60.0), "WorkerHTTP");
        healthy.watchdog_time = real_time();
        server.workers.insert(1, healthy);
        server.workers_http.insert(1, WorkerHandle::new(1, Some(60.0), "WorkerHTTP"));
        // a worker without a watchdog: never timed out
        server.workers.insert(2, WorkerHandle::new(2, None, "WorkerCron"));
        server.workers_cron.insert(2, WorkerHandle::new(2, None, "WorkerCron"));

        // nothing expired: no kill (an expired watchdog would hit the
        // todo!() of worker_kill's graceful signals)
        server.process_timeout().await.unwrap();
        assert_eq!(server.workers.len(), 2);
    }

    #[test]
    fn worker_pop_unregisters_the_worker() {
        let mut server = PreforkServer::new_with_config(test_app(), &test_config());
        server.workers.insert(1, WorkerHandle::new(1, Some(60.0), "WorkerHTTP"));
        server.workers_http.insert(1, WorkerHandle::new(1, Some(60.0), "WorkerHTTP"));
        server.workers_cron.insert(1, WorkerHandle::new(1, Some(60.0), "WorkerCron"));

        server.worker_pop(1);
        assert!(server.workers.is_empty());
        assert!(server.workers_http.is_empty());
        assert!(server.workers_cron.is_empty());

        // popping an unknown pid is not an error
        server.worker_pop(99);
    }

    #[test]
    fn worker_kill_pops_workers_we_do_not_own() {
        let mut server = PreforkServer::new_with_config(test_app(), &test_config());
        // except OSError as e: if e.errno == errno.ESRCH: self.worker_pop(pid)
        let mut handle = WorkerHandle::new(7, Some(60.0), "WorkerHTTP");
        handle.child = None;
        server.workers.insert(7, handle);
        server.workers_http.insert(7, WorkerHandle::new(7, Some(60.0), "WorkerHTTP"));

        server.worker_kill(7, Signal::SigTerm).unwrap();
        assert!(server.workers.is_empty());
        assert!(server.workers_http.is_empty());

        // an unknown pid is popped too (no ESRCH to raise here)
        server.worker_kill(1234, Signal::SigKill).unwrap();
    }

    #[tokio::test]
    async fn sleep_updates_the_watchdog_of_pinged_workers() {
        let mut server = PreforkServer::new_with_config(test_app(), &test_config());
        let mut worker = WorkerHandle::new(1, Some(60.0), "WorkerHTTP");
        worker.watchdog_time = 0.0;
        server.workers.insert(1, worker);
        // the worker pinged: sleep() sees the pipe ready and refreshes the
        // watchdog without waiting the beat
        pipe_ping(&server.workers.get(&1).unwrap().watchdog_pipe);
        server.beat = 60.0;
        let started = std::time::Instant::now();
        server.sleep().await;
        assert!(started.elapsed() < Duration::from_secs(1));
        let worker = server.workers.get(&1).unwrap();
        assert!(worker.watchdog_time > 0.0);
        assert!(!worker.watchdog_pipe.has_pending());
    }
}
