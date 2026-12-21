# service-server
- Crate: odoo-service (unit crate `porting/tmp/units/service-server`)
- Source: odoo/service/server.py (all lines except 259–770: the
  `ThreadedServer`/`GeventServer` of unit service-threaded, and except
  1148–1411: the `Worker`/`WorkerHTTP`/`WorkerCron` classes, which no unit
  covers yet — see For the integrator)
- Status: partial (all assigned symbols ported; the blocked integration
  points are `todo!()` and listed below)

## Ported
- server.rs (entry, mirror of the module-level parts):
  `SLEEP_INTERVAL`, `GEVENT_STOP_TIMEOUT`, `_RELOAD_EXIT_CODE`, the
  `Signal` enum (SIGINT/SIGTERM/SIGHUP/SIGCHLD/SIGQUIT/SIGUSR1/SIGUSR2/
  SIGTTIN/SIGTTOU/SIGKILL with Python's signal names in `Display`) and
  `StopSignal` (the Python `KeyboardInterrupt`), `set_limit_memory_hard`
  (+ pure `limit_memory_hard_value`: the gevent override only when evented,
  0 = falsy = disabled), `pipe_new`/`pipe_ping`/`empty_pipe` (a
  pending-ping counter + `Notify` — see Deviations), `cron_database_list`
  (+ injectable `cron_database_list_with`), `App` (the opaque
  `odoo.http.router.root` handle), `CommonServer` (`__init__` fields app/
  interface/port/pid via `new`/`new_with_config`, `close_socket` —
  `todo!`, the `on_stop` classmethod over a global `_on_stop_funcs`
  Vec, `stop()` running and keeping the callbacks with `catch_unwind`
  as the `except Exception`), the `server` / `server_phoenix` globals
  (`server()` guard accessor + `set_server_phoenix`),
  `load_server_wide_modules` (the `web` hint message, the failed-load
  error), `_reexec` (+ pure `reexec_args`: stripped argv, `-u modules`
  appended, the binary prepended when argv[0] is neither the full path
  nor the basename), `preload_registries` (+ pure `registries_lru_size`:
  `ODOO_REGISTRY_LRU_SIZE`, the posix 15MiB-per-registry sizing with the
  2048MiB fallback, the dbnames>count sizing; `Registry.idle_timeout`
  from `ODOO_REGISTRY_MAX_IDLE_TIMEOUT`; the per-db loop through
  `odoo::logging::with_dbname`, `update_module` derived from
  init/update/reinit, `Registry::new(...)`, the critical failure → -1),
  `start` (server selection: prefork when `config['workers']`, else
  `todo!` for the threaded/axum server; the `test_enable` warning; the
  autoreload watcher selection — the Python ImportError path: warn and
  disable; `server.run`; the phoenix re-exec; `rc if rc else 0`),
  `restart` (Windows: `_reexec` on a thread; unix: `todo!`), and
  `pub type Server = PreforkServer` (with the doc: threaded mode is the
  axum server of odoo-http, gevent is dropped).
- server/prefork.rs (lines 773–1145): `PreforkServer` with every field
  (`base: CommonServer`, population, timeout, limit_request,
  cron_timeout — `0 → None`, `-1 → timeout`, beat 4, socket, workers_http/
  workers_cron/workers, generation, queue, servers_gevent, pipe) and every
  method: `__init__` (`new`/`new_with_config`), `signal_handler`
  (queue < 5 or SIGCHLD, pipe_ping), `worker_spawn` (`todo!`, see below),
  `gevent_spawn` (`todo!`), `worker_pop`, `worker_kill` (SIGKILL through
  the child handle, unknown pid = the ESRCH pop), `process_signals`
  (SIGINT/SIGTERM/SIGHUP → `StopSignal`, SIGHUP sets the phoenix,
  SIGQUIT → dumpstacks, SIGUSR1/2 → ormcache stats, SIGTTIN/SIGTTOU resize
  the population), `process_zombie` (reaps the children it owns; exit
  code 3 = "Worker (pid): dead"), `process_timeout` (SIGQUIT + 0.1s +
  SIGKILL on expired watchdogs), `check_registries` (the process_spawn
  closure: signaling check through `registry.cursor` +
  `Environment::new(cr, SUPERUSER_ID, {})`, close_all), `process_spawn`
  (the three while-loops over population/gevent_workers/max_cron_threads),
  `sleep` (`select()` over the worker pipes + the wakeup pipe + the signal
  channel, `beat` timeout, watchdog refresh + empty_pipe of the ready
  fds), `start` (the wakeup pipe, the signal streams → channel forwarder —
  all nine handlers on unix, Ctrl-C/Ctrl-Close on Windows; the socket:
  ODOO_HTTP_SOCKET_FD reload, socket activation fd 3, default bind with
  the port-0 `config['http_port']` update, the getsockname log line),
  `fork_and_reload` (`todo!`), `stop_workers_gracefully`, `stop`
  (phoenix branch, socket close, on_stop, gevent SIGKILL / workers
  SIGTERM), `run` (preload, stop-after-init, close_all before fork,
  ODOO_READY_SIGHUP_PID, the `while True` beat with the
  KeyboardInterrupt / BaseException arms mapped to `LoopError::{Stop,
  Failed}` and -1). Plus `WorkerClass` (the `klass` argument as an enum —
  the worker classes live in another unit) and `WorkerHandle` (the
  parent-side stand-in for the `Worker` objects: pid, child,
  watchdog_time, watchdog_timeout, watchdog_pipe, class_name, `close`).
- server/watchdog.rs (lines 117–205): `FSWatcherBase::handle_file` (the
  .py / `.~` filter via `is_watched_python_file`, the OSError arm, the
  read + `\n`), `FSWatcherWatchdog` (`new`, `dispatch` over
  `WatchdogEventKind`/`WatchdogEvent` with the dest_path-or-src_path rule,
  `start`/`stop` — `todo!`), `FSWatcherInotify` (`new`, `started`,
  `run` — `todo!`, `handle_new_directory` = the os.walk recursion,
  `start`/`stop` — `todo!`).
- 19 `#[test]`s, no database, no spawned process: pipe ping/empty/
  capacity-drop/wake, limit_memory_hard selection, cron_database_list
  precedence, reexec_args rules (argv[0] full path/basename/absent, -u
  modules, empty argv), registries_lru_size (env, memory sizing, dbnames
  sizing, int() error), CommonServer defaults + on_stop callbacks
  (run/caught/kept), PreforkServer config init (workers, timeout,
  limit_request, cron_timeout 0/-1/30, beat, empty maps, CommonServer
  fields), signal_handler queue cap + SIGCHLD + pipe ping,
  process_signals (Ttin/Ttou/Term/Int/Hup+phoenix), process_timeout
  (healthy + no-watchdog workers not killed), worker_pop (all three
  maps), worker_kill (ESRCH pop), sleep (pinged worker's watchdog
  refreshed without waiting the beat), is_watched_python_file,
  watchdog dispatch (directory ignored, non-.py skipped, dest_path
  preferred).

## Not ported (todo!() in code)
- server.py:113 `modules.db.list_dbs(force=True)` — unit modules-db —
  `list_dbs_force` (seam); the `db_name` branch of
  `cron_database_list_with` is real and tested.
- server.py:127 `compile(source, path, 'exec')` — the port has no python
  compiler, so the autoreload decision cannot be made —
  `FSWatcherBase::handle_file` after the read (the filter and the OSError
  arm are real).
- server.py:142/158 watchdog `Observer` + `odoo.addons.__path__` — needs
  the `notify` crate (not in odoo-service/Cargo.toml) and the addons
  paths (unit modules-graph) — `FSWatcherWatchdog::{start, stop}`.
- server.py:176 inotify `InotifyTrees.event_gen` — Linux-only backend,
  same `notify` gap — `FSWatcherInotify::run`.
- server.py:196/202 inotify watcher `start`/`stop` (the thread + watch
  release) — same gap — `FSWatcherInotify::{start, stop}`.
- server.py:229 `close_socket` (`sock.shutdown(SHUT_RDWR)` + the EBADF/
  ENOTCONN errno dance) — no shutdown API for a listener in std/tokio
  (sockets close on drop).
- server.py:808 `os.fork()` + `worker.run()` in `worker_spawn` — the port
  re-executes the server binary with a designed `--worker=<http|cron>`
  argument; the child entry point needs the cli (units cli-base /
  cli-server) and the Worker classes (unit service-threaded; today a
  spawned child would run the whole server again, so the spawn stays
  pending). `generation` is incremented, the registry selection is
  written.
- server.py:827 `gevent_spawn` — gevent is dropped (tokio); no process
  to spawn.
- server.py:849 `os.kill(pid, sig)` for the graceful signals (SIGINT/
  SIGTERM/SIGQUIT) in `worker_kill` — needs a process-signal API
  (libc/signal-hook); the SIGKILL arm works through `Child::kill`.
- server.py:967/968 `log_ormcache_stats` — missing from the odoo-orm shim
  snapshot of this unit (it landed in odoo-orm after the snapshot was
  taken; present in the working tree, unit orm-core) — private seam
  `log_ormcache_stats()` in prefork.rs; the integrator replaces its body
  with `odoo_orm::cache::log_ormcache_stats()` at the three call sites
  (start's SIGUSR1/2 registration and `process_signals`).
- server.py:1000 `fork_and_reload` — needs fd passing (clearing
  FD_CLOEXEC on the listening socket, unix) and a shutdown-wait child
  entry point.
- server.py:1050 `psutil.Process(pid).is_running()` in
  `stop_workers_gracefully` (the reload case) — needs a process-metrics
  crate (sysinfo / windows-sys).
- server.py:1123 `os.kill(ODOO_READY_SIGHUP_PID, SIGHUP)` in `run` —
  needs a process-signal API.
- server.py:1427 `modules.module.load_openerp_module` — unit
  modules-graph — `load_openerp_module` (seam); the loop, the `web`
  hint and the failure log are real.
- server.py:1482 `signal.signal(SIGHUP, SIG_IGN)` before `os.execve` in
  `_reexec` — needs a signal API; the exec itself is ported
  (`Command::spawn` + `exit`, see Deviations).
- server.py:1508 `Registry.registries.count = registries_size` in
  `preload_registries` — the odoo-orm shim exposes no setter (and no
  getter) for the LRU count — `set_registries_count` (seam; the size
  computation `registries_lru_size` is real and tested, and the live
  count is read as the 42 default).
- server.py:1514 `profiler.Profiler(db, collectors)` around the preload
  loop when `ODOO_PROFILE_PRELOAD` is set — the odoo-tools profiler is
  itself pending (profiler.rs:559, unit tools-g).
- server.py:1528–1550 the `config['test_enable']` post-install suite
  (`odoo.tests.loader`, unit tests) + `registry._assertion_report`
  (not modelled by the odoo-orm shim, unit orm-registry) —
  `test_report_failed` (seam; returns the `rc += 1` failure flag).
- server.py:1597 the threaded server branch of `start` — the threaded
  mode is the axum server of odoo-http (unit http-server; ThreadedServer:
  unit service-threaded).
- server.py:1632 `os.kill(server.pid, SIGHUP)` in `restart` (unix) —
  needs a process-signal API; the Windows branch (`_reexec` on a thread)
  is real.

## Dropped (no Rust equivalent needed)
- `import gevent` / `gevent.signal` / the coroutine pools and the whole
  GeventServer selection (`odoo.evented` is always False in the port) —
  tokio replaces gevent; `gevent_workers` bookkeeping (`servers_gevent`)
  is kept because `worker_pop`/`stop` reference it.
- server.py:1590–1596 the `MALLOC_ARENA_MAX` / `mallopt` glibc tuning in
  `start` — exists to keep glibc arenas small under the GIL; no Rust
  counterpart.
- server.py:39-40 the Windows shim `signal.SIGHUP = -1` — the `Signal`
  enum exists on every platform instead.
- server.py:26-48 the `fcntl` / `inotify` / `watchdog` / `setproctitle`
  imports and the `setproctitle` fallback — no fd-level fcntl and no
  process-title API in std; the worker process titles belong to the
  Worker classes (another unit).
- `dumpstacks(sig, frame)` / `log_ormcache_stats(sig, frame)` argument
  shapes — the port calls `odoo_tools::misc::dumpstacks()` and the
  ormcache seam without arguments.
- server.py:1138 `except SystemExit: raise` in the main loop — no
  SystemExit exception in Rust (a child exits with a code; the parent
  sees it in `process_zombie`).
- server.py:950 the `EINTR` handling of `sleep` (pep-0475) — tokio has no
  interrupted syscalls.
- `_logger = logging.getLogger(__name__)` and
  `_logger.getChild(classname)` → the `log` macros with the Python logger
  names as targets (`odoo.service.server.PreforkServer`,
  `odoo.service.server.CommonServer`).

## Deviations from the Python behaviour
- `os.fork()` → re-exec of the server binary: Python workers are forked
  children running `worker.run()` in the parent's image; the port's
  design (written in `worker_spawn`'s doc comment) re-executes the binary
  with `--worker=<http|cron>` plus the stripped argv. Consequence: the
  parent keeps `WorkerHandle`s with an owned `std::process::Child` (the
  reaping of `process_zombie` polls `try_wait` instead of
  `os.waitpid(-1, WNOHANG)`; a pid the parent does not own is treated as
  the `ESRCH` of the Python source and popped).
- The self-pipe trick (`os.pipe()` + `O_NONBLOCK` + `FD_CLOEXEC` +
  `select`) becomes `SignalPipe`: a pending-ping `AtomicUsize` (capacity
  65536 = the os pipe buffer; pings beyond it are dropped like the
  Python `BlockingIOError`) plus a `tokio::sync::Notify`. `pipe_ping`
  takes the pipe (Python takes the `(r, w)` tuple and writes `pipe[1]`),
  `empty_pipe` resets the counter (Python reads bytes until empty).
  The pipes are process-local: nothing to mark close-on-exec, and
  spawned processes never see them, so the cross-process worker→parent
  heartbeat comes with the real worker design (see For the integrator).
- The OS signal handlers run in signal context in Python; the port
  registers tokio signal streams whose tasks forward each signal through
  an unbounded channel, and `run` delivers them to `signal_handler` at
  the top of every beat (also selected on in `sleep`, so the latency is
  not a full beat). On unix all nine signals are registered; on Windows
  only Ctrl-C (→ SIGINT) and Ctrl-Close (→ SIGTERM) exist, the other
  handlers of the Python source have no console equivalent.
- `worker_spawn(klass, workers_registry)` drops its second argument: it
  is always `self.workers_http` or `self.workers_cron`, which a
  `&mut self` method picks itself (Rust cannot borrow both).
- `os.execve(sys.executable, args, os.environ)` in `_reexec` →
  `Command::new(current_exe).args(args).spawn()` + `std::process::exit(0)`:
  a Rust process cannot replace its own image, so the port spawns and
  stops; the environment (and with it the `LISTEN_*` variables) is
  inherited. The `DEBUGPY_RUNNING` supervisor design is Dropped.
- `preload_registries` is `async` (`Registry::cursor` and `close_all`
  are); Python's is sync. `Registry::new` of the shim has no
  `update_module` parameter — the loader derives it from the module
  lists (identical truth value to Python's
  `config['init'] or config['update'] or config['reinit']`).
- `preload_registries` returns `OdooResult<i32>`: a non-numeric
  `ODOO_REGISTRY_LRU_SIZE` / `ODOO_REGISTRY_MAX_IDLE_TIMEOUT` is the
  Python `int()` ValueError propagated to the caller instead of crashing
  the process from inside; a negative idle timeout is clamped to 0
  (`drop_idle` treats <= 0 as disabled, which is what a negative Python
  timeout achieves).
- `stop_workers_gracefully(respawn_time)` takes the default argument
  explicitly (`0.0`); the truthiness test `if respawn_time:` becomes
  `!= 0.0`.
- `CommonServer::stop` catches callback panics with `catch_unwind` (the
  Python `except Exception`) and keeps `_on_stop_funcs` so a second stop
  runs the callbacks again, like the class attribute.
- `prefork` signals are an enum, not ints: `signal_handler`'s "Dropping
  signal: %s" logs the Python signal names (`Display` = "SIGTERM" ...).
- `sleep()` wakes on the first ready pipe (Python's `select` returns the
  full ready list); the watchdog refresh afterwards covers every pipe
  with a pending ping, so the observable update is the same.
- The default bind of `start()` goes through `tokio::net::TcpListener::
  bind`: the `backlog=8 * population` and the explicit AF_INET6 /
  `dualstack_ipv6` selection of `socket.create_server` are the listener
  defaults. The reload / socket-activation branches adopt a raw fd
  (`from_raw_fd`, unix) exactly like `socket.socket(fileno=...)` /
  `socket.fromfd(3, ...)`.
- `App` (the `self.app` of the servers) is an opaque
  `Arc<dyn Any + Send + Sync>`: odoo-http is above this unit's compile
  frontier; the integrator replaces the alias with the application type.

## Dependencies added
- none in `crates/core/odoo-service/Cargo.toml` (only `odoo`,
  `odoo-tools`, `odoo-orm`, `tokio`, `futures`, `indexmap`, `log` are
  used, all already declared).
- `porting/tmp/units/service-server/Cargo.toml`:
  `odoo-orm = { path = "deps/odoo-orm" }` — the generator bug (Without
  checked before the shims) dropped the shim dependency; added by hand,
  then the integrator's regeneration restored it (the current file is
  correct; a duplicate line it briefly carried was removed).

## For the integrator
- **The Worker classes (server.py:1148–1411) have no unit yet.** They
  must land in `server_threaded.rs` (unit service-threaded) or a new
  `server/worker.rs`; `WorkerHandle` (prefork.rs) is the documented
  stand-in for them and should be replaced by the real worker type once
  they exist (its fields are exactly what `PreforkServer` touches:
  pid, child, watchdog_time, watchdog_timeout, watchdog_pipe,
  class_name).
- Design decision to ratify: the worker child is re-executed with
  `--worker=<http|cron>` + the stripped argv (see `worker_spawn`'s doc
  comment). The cli units must add that hidden entry point; then
  implement `worker_spawn`'s spawn step (build the `Command`, store the
  `Child` in the `WorkerHandle`, register it in both the workers map and
  the workers_registry) and decide how the child's heartbeat reaches the
  parent (a real IPC pipe per worker, since the `SignalPipe` channels
  are process-local).
- Replace the `log_ormcache_stats()` seam (prefork.rs) with
  `odoo_orm::cache::log_ormcache_stats()` — the shim snapshot predates
  it; the working tree of odoo-orm already has it.
- Replace `set_registries_count` / the `DEFAULT_REGISTRIES_COUNT` read
  with a getter/setter for `Registry.registries.count` (orm-registry
  shim), keeping `registries_lru_size` as-is.
- Replace `test_report_failed` with the real post-install block:
  `odoo.tests.loader` (unit tests) for `make_suite`/`run_suite` and
  `registry._assertion_report` (orm-registry) for the `rc += 1` check;
  the call site shows the exact Python lines.
- Unlock the process-signal gaps with `libc` or `signal-hook` in
  odoo-service: `worker_kill`'s graceful signals (SIGINT/SIGTERM/
  SIGQUIT), `run`'s ODOO_READY_SIGHUP_PID ping, `restart`'s
  `os.kill(server.pid, SIGHUP)` and `_reexec`'s SIGHUP-IGN across the
  exec.
- Unlock `fork_and_reload` once fd passing is decided (clear FD_CLOEXEC
  on the listening socket fd, export ODOO_HTTP_SOCKET_FD, spawn the
  shutdown-wait child); `stop`/`stop_workers_gracefully` are already
  written around it.
- Add the `notify` crate to odoo-service and wire the watchers:
  `FSWatcherWatchdog::{start, stop}` (Observer over the addons paths),
  `FSWatcherInotify::{run, start, stop}`; then `start()`'s module-level
  watcher selection (currently the Python ImportError path: warn and
  disable) picks a real watcher, and `FSWatcherBase::handle_file` needs
  a decision for what "compiles a python file" means in the Rust port
  (today it stays `todo!()` after the filter and the read).
- `start()`/`router_root`: replace the seam with
  `odoo_http::router::root` and the `App` alias with the application
  type; decide who owns the listening socket — `PreforkServer::start`
  binds it (like the Python source) and logs
  "HTTP service running on host:port", while docs/HTTP_DESIGN.md §9
  says the axum server listens; hand the bound listener to
  `axum::serve` instead of letting odoo-http bind again.
- `cron_database_list` / `load_server_wide_modules`: replace
  `list_dbs_force` with `odoo_modules::db::list_dbs` (unit modules-db)
  and `load_openerp_module` with `odoo_modules::module::
  load_openerp_module` (unit modules-graph).
- The profiler gate in `preload_registries` (`ODOO_PROFILE_PRELOAD`)
  becomes the real `profiler.Profiler(db, collectors)` context once
  unit tools-g's `Profiler::end` lands.
- `gevent_spawn` stays `todo!()` unless the port grows a gevent
  equivalent; `servers_gevent` (a `HashMap<u32, Child>`) is kept for
  `worker_pop`/`stop`.
