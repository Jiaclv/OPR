# service-workers
- Crate: odoo-service (unit crate `porting/tmp/units/service-workers`)
- Source: odoo/service/server.py lines 1148–1411 (`Worker`, `WorkerHTTP`,
  `WorkerCron`)
- Status: complete (all assigned symbols ported; the blocked environment
  seams are `todo!()` and listed below)

## Ported
- server_workers.rs, one file (no submodules needed; ~880 lines with tests):
  - `Worker` (struct + impl): every field of `__init__` (`multi` — the
    `PreforkServer` itself, `watchdog_time`, `watchdog_pipe`,
    `eintr_pipe` folding `wakeup_fd_r`/`wakeup_fd_w`, `watchdog_timeout`,
    `ppid`, `pid` (`None` until start), `alive` (`Arc<AtomicBool>` shared
    with the signal tasks), `failed` (the recorded SIGXCPU raise),
    `request_max`, `request_count`, `class_name`, `logger` = the
    `_logger.getChild(classname)` target string); `setproctitle`,
    `close`, `signal_handler` (+ the shared `handle_signal` the signal
    tasks call), `signal_time_expired_handler` (+ `handle_time_expired`),
    `sleep` (select over the listening socket / wakeup pipe / `multi.beat`,
    then `empty_pipe`), `check_limits` (+ injectable `check_limits_with`:
    parent-changed suicide, request budget, `limit_memory_soft`, then
    `set_limit_memory_hard()` from crate::server and the RLIMIT_CPU
    refresh seam), `process_work` (the empty base), `start` (pid,
    proctitle, "Alive", SIGINT → `signal_handler` and SIGXCPU →
    `signal_time_expired_handler` as tokio signal tasks — Ctrl-C on
    Windows; the SIG_DFL five need no registration), `stop`, and the
    inherited `run`/`_runloop` as the generic [`worker_run` /
    `worker_runloop` / `worker_beat`] over the `WorkerSubclass` trait
    (Rust has no inheritance; `WorkerHTTP`/`WorkerCron` hold `base`).
  - `WorkerHTTP`: `__init__` (`sock_timeout` from
    `ODOO_HTTP_SOCKET_TIMEOUT` via the injectable
    `sock_timeout_from_env`, default 2, empty = falsy = default, bad
    value = the `float()` error), `process_request` (TCP_NODELAY real,
    setblocking/settimeout owned by the http server unit, FD_CLOEXEC
    dropped, `HTTPSocket.process_request` → `todo!`, request_count
    increment kept after it), `process_work` (accept, the
    `ConnectionAbortedError` arm = pass, `BlockingIOError` cannot happen
    in an async accept, `with client:` = close on drop).
  - `WorkerCron`: `__init__` (`alive_time = Instant::now()`,
    `watchdog_timeout = multi.cron_timeout`, `db_queue`, `db_count`), a
    `sleep` that only really sleeps when the queue is empty (chorus
    interval `SLEEP_INTERVAL + pid % 10` via `chorus_intervals`, the
    `time.sleep(pid/100 % .1)` stagger, wakeup select + `empty_pipe`;
    the pg end is the `poll_pg_connection` seam), `check_limits` (+
    `check_limits_with`: the base limits then the
    `limit_time_worker_cron` max age), `process_work` (list databases
    through `crate::server::cron_database_list`, `pg_notifies` seam, the
    notified-first queue via the injectable `queue_databases`,
    `setproctitle(db)`, `IrCron._process_jobs` called by name through
    `Registry::get_or_new` + `Environment::new` + `env.model("ir.cron")
    .call("_process_jobs", ...)` (docs/ORM_DESIGN.md §5), `close_db`
    when `db_count > 1`, request_count and the `limit_request` warning
    with the Python message verbatim including its "dabatases" typo),
    `start` (os.nice seam, `Worker::start`, `multi.socket = None`,
    `ODOO_REGISTRY_LRU_SIZE_CRON` → the registries-count seam,
    `db_connect(config['db_system'])`, `SELECT pg_is_in_recovery()`,
    `LISTEN cron_trigger` or the recovery warning, commit), `stop`
    (close the connection then the cursor). `run` re-exposed on each
    concrete type; the loop returns the child exit code (0 clean, 1 for
    the `SystemExit(1)` arm).
- 8 `#[test]`s, no database, no spawned process, no signal delivery:
  init reads the config (Worker/WorkerHTTP/WorkerCron, incl. the
  cron_timeout 30/0 cases and the socket-timeout env variants), the
  signal state machine (signal_handler → alive=false + wakeup ping,
  signal_time_expired_handler → failed + wakeup ping, alive untouched),
  check_limits rules (parent changed, request budget, memory soft limit
  above/below, cron max age and its `limit_time_worker_cron` 0/3600
  arms — the global config is set and restored inside the test),
  queue_databases ordering (notified first filtered to listed, unknown
  dropped), cron_database_list cooperation (db_name set, list_dbs never
  called), chorus interval arithmetic.

## Not ported (todo!() in code)
- server.py:1167 `setproctitle('odoo: ...')` — `Worker::setproctitle` —
  no process-title API in std, no setproctitle dependency (called from
  `Worker::start` and `WorkerCron::process_work`).
- server.py:1197 `os.getppid()` in `check_limits` — `getppid()` — no
  parent-pid API in std (libc / windows-sys).
- server.py:1205 `memory_info(psutil.Process(os.getpid()))` —
  `current_process_memory()` — needs a process-metrics crate (sysinfo /
  windows-sys GetProcessMemoryInfo).
- server.py:1213 `resource.getrusage` + `setrlimit(RLIMIT_CPU)` (unix) —
  `update_rlimit_cpu()` — needs an rlimit API (libc).
- server.py:1299 `HTTPSocket(client, addr).process_request()` in
  `WorkerHTTP::process_request` — unit http-server.
- server.py:1336 `self.dbcursor._cnx.poll()` in `WorkerCron::sleep` —
  `poll_pg_connection()` — no LISTEN/NOTIFY access through the sqlx
  simple-query cursor.
- server.py:1357 `pg_conn.notifies` (the `cron_trigger` payloads) in
  `WorkerCron::process_work` — `pg_notifies()` — same gap.
- server.py:1390 `os.nice(10)` in `WorkerCron::start` — `os_nice()` —
  no nice API in std (libc); the non-unix build keeps the Python
  AttributeError behaviour as a no-op.
- server.py:1395 `Registry.registries.count = int(...)` in
  `WorkerCron::start` — `set_registries_count_cron()` — no setter for
  the LRU count in the odoo-orm shim (same gap as server.rs's
  `set_registries_count`, unit orm-registry).
- Because of the `setproctitle` seam, `Worker::start` and therefore
  `run()` cannot execute yet; they compile and are exercised by the
  integration entry point only.

## Dropped (no Rust equivalent needed)
- `random.seed()` in `Worker.start` — the port never forks; a
  re-executed worker starts with a freshly seeded generator.
- The `fcntl.FD_CLOEXEC` + `setblocking(0)` of `multi.socket` in
  `Worker.start` and of the accepted client in `process_request` — no
  fork to leak fds to; the tokio listener/stream is non-blocking by
  construction.
- `signal.pthread_sigmask(SIG_BLOCK, ...)` in `_runloop` — the port's
  signal handlers are tokio tasks; there is no signal mask to pin on
  the work loop.
- The `threading.Thread(daemon=True)` split of `Worker.run` — same
  reason: the handlers run as tasks, the loop runs in the caller's task.
- `signal.signal(SIGTERM/SIGHUP/SIGCHLD/SIGTTIN/SIGTTOU, SIG_DFL)` in
  `Worker.start` — no stream is registered for them and the re-exec
  already reset their disposition, so the OS default is in force.
- The `except OSError ... errno.EINTR` arms of both `sleep`s — tokio has
  no interrupted syscalls.
- The `BlockingIOError` arm of `WorkerHTTP.process_work` — an async
  accept waits instead of returning EWOULDBLOCK.

## Deviations from the Python behaviour
- `Worker.multi` is an owned `PreforkServer` (Python: the forked child
  shares the server object). The `--worker=<http|cron>` child entry
  point rebuilds it from the configuration (`PreforkServer::new`), sets
  the listening socket and passes it to `WorkerHTTP::new` /
  `WorkerCron::new` — see For the integrator.
- Inheritance → composition: `WorkerHTTP`/`WorkerCron` hold their
  `Worker` as `base`; the overridden methods go through the
  `WorkerSubclass` trait (`base`, `start`, `sleep`, `check_limits`,
  `process_work`, `stop`), and `run`/`_runloop` are the generic
  `worker_run`/`worker_runloop`/`worker_beat` shared by all three
  types (Worker itself implements the trait too, like the Python base
  class).
- `alive` is an `Arc<AtomicBool>` (the signal tasks mutate it) with
  `set_alive`/`is_alive`; `signal.set_wakeup_fd(self.wakeup_fd_w)` is
  folded into the wakeup-pipe ping that every registered handler and
  `signal_time_expired_handler` performs (that is what the Python
  wakeup fd achieves: break an in-flight select).
- `signal_time_expired_handler` cannot raise into the loop: it records
  the failure in `Worker.failed`; the runloop leaves before
  `process_work` and `run` returns exit code 1 (the Python
  `SystemExit(1)` — which CPython swallows in the daemon thread; the
  port hands it to the re-exec child entry point instead). `run`
  therefore returns `OdooResult<i32>` where Python returns None.
- `WorkerHTTP.process_request` takes an owned tokio `TcpStream` +
  `SocketAddr` (Python: a blocking socket object); the
  `setblocking(1)`/`settimeout(sock_timeout)` pair belongs to the HTTP
  server unit (the deviation is documented at the call site and the
  `sock_timeout` field is kept).
- `WorkerCron.sleep` selects on the wakeup pipe and the chorus timeout
  only; the Python also selects on the pg connection fd — with no
  notify access (see todo!s) there is nothing to deliver on that end.
- `WorkerCron.stop` closes the connection pool of the cursor's database
  (`close_db(dbname)`) then the cursor; Python closes the raw
  connection then the cursor. Errors are ignored like psycopg2's
  idempotent close.
- `set_registries_count_cron` clamps the parsed LRU size at 0
  (`usize`); Python assigns the int as is.
- The logger is the target string `odoo.service.server.<ClassName>`
  (`_logger.getChild`); log records carry the Python messages verbatim
  (including the "dabatases" typo of process_work).
- `WorkerHTTP::new` returns `OdooResult` (the Python `float()` of a bad
  `ODOO_HTTP_SOCKET_TIMEOUT` crashes at construction; the port
  propagates instead of panicking).

## Dependencies added
- none (uses `odoo`, `odoo-tools`, `odoo-orm` (the unit shim), `tokio`,
  `log` — all already declared; `libc`/`sysinfo`/`setproctitle` would be
  needed to clear the todo!s above).

## For the integrator
- The unit delivers the child side of the re-exec design: the hidden
  cli entry point `--worker=<http|cron>` should build the `multi`
  (`PreforkServer::new(router_root())`), set `multi.socket` to the
  inherited/bound listener, construct `WorkerHTTP::new(multi)?` or
  `WorkerCron::new(multi)`, and `std::process::exit(code)` on the
  `Ok(code)` of `.run().await` (0/1 mirror the Python `exit()` /
  `SystemExit(1)`).
- Replace `WorkerHandle` (server/prefork.rs) with the real worker type
  or keep the handles parent-side: the parent still needs pid, child,
  watchdog_time/timeout and — for the beat — a real cross-process
  heartbeat. The `SignalPipe`s of this unit are process-local (the
  `watchdog_pipe` pings of `_runloop` do not reach the parent yet); the
  per-worker IPC pipe decision documented in service-server's status
  file applies to `Worker.watchdog_pipe` / `Worker.eintr_pipe`.
- `WorkerHTTP::process_request`: replace the `todo!()` with the
  HTTPSocket serve step of unit http-server (the doc comment at the
  call site shows the Python lines); the request_count increment after
  it is already in place.
- Clear the environment seams as the dependencies land: `setproctitle`
  (or drop the titles), `libc` for `os.nice`/`os.getppid`/RLIMIT_CPU
  and `sysinfo`/windows-sys for the memory read;
  `set_registries_count_cron` joins server.rs's `set_registries_count`
  as one orm-registry LRU-count setter.
- The LISTEN/NOTIFY gap (`pg_notifies`, `poll_pg_connection`) needs a
  decision in odoo::sql_db (sqlx PgConnection has
  `next_notification`/`notices`; the simple-query path discards them).
  Until then `WorkerCron::process_work`/`sleep` cannot run.
- `WorkerCron::process_work` calls `_process_jobs` by name through the
  dynamic dispatch — the base addon unit must register
  `_process_jobs` on `ir.cron` (staticmethod → a model-level method).
