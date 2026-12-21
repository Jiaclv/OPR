# service-threaded
- Crate: odoo-service
- Source: service/server.py (lines 259-770: `ThreadedServer`, `GeventServer`)
- Status: complete (with `todo!()` gaps that other units own — see below)

## Ported
- server_threaded.rs: `SLEEP_INTERVAL` / `GEVENT_STOP_TIMEOUT` constants, the
  `server_phoenix` flag (accessors), `Signal`/`SignalAction` (handler outcomes
  instead of raised `KeyboardInterrupt`/`os._exit`), `StopEvent`
  (`threading.Event`), `SignalStreams` (the `signal.signal(...)` calls as
  tokio listeners) and `wait_signal`, the thread registry (`ThreadType`,
  `ThreadMeta`, `enumerate_threads`, `spawn_daemon_task`, ... — this port's
  `threading.enumerate()` plus the `thread.type`/`start_time`/
  `processing_http` attributes the Python source attaches to its threads),
  `CommonServer` as `CommonServerFields` (+ `on_stop`/`stop`,
  `close_socket`, `Application` placeholder type), `ThreadedServer` (all 12
  methods: `__init__`, `signal_handler`, `process_limit`, `cron_thread`
  incl. the `_run_cron` structure and the db ordering logic, `cron_spawn`,
  `http_client_thread`, `http_server_thread` (bind + accept loop +
  `max_http_threads` semaphore), `http_spawn`, `start`, `stop`, `run`,
  `reload`) and `GeventServer` (all 8 methods: `__init__`,
  `sigint_handler`, `process_limits`, `watchdog`, `http_client_greenlet`,
  `start`, `stop`, `run`), plus the pure helpers `bind_address`,
  `check_all_due`, `cron_databases_this_beat`, `cron_thread_names`,
  `http_spawn_requested`, `number_of`. 26 unit tests (config parsing/defaults
  for ports/interface/cron-thread counts, signal→action mapping incl. the
  phoenix flag, process_limit memory/time logic with injected counters and
  thread tables, cron database ordering, gevent limits with
  `limit_memory_soft_gevent`, stop-event, on-stop registry with panics,
  thread registry lifecycle).

## Not ported (todo!() in code)
- `ThreadedServer::run` — `preload_registries` under `Registry._lock`
  (service/server.py:587; unit service-server / orm-registry). The wait loop
  after it is fully ported; the stop-branch test report (server.py:590)
  needs `odoo.tests` + `Registry.registries` (same units).
- `ThreadedServer::process_limit` — needs `memory_info(psutil.Process())`
  (server.py:311; no process-metrics crate; the logic itself is
  `process_limit_with`, tested — wire `process_limit_with(&config(), memory,
  &enumerate_threads(), time_now(), &thread_is_alive)` at integration).
- `ThreadedServer::run_cron` — two gaps: the LISTEN/NOTIFY wait
  (`select.select` + `pg_conn.poll()` + `pg_conn.notifies`, server.py:374;
  the pooled sqlx Cursor has no notify API — a sqlx `PgListener` through the
  pool would be needed, sqlx is not a dependency of this crate) and
  `cron_database_list` → `odoo.modules.db.list_dbs` (server.py:395; unit
  service-server / modules-db).
- `ThreadedServer::run_cron` per-database body — `IrCron._process_jobs`
  (server.py:410; addon base, `ir_cron`).
- `ThreadedServer::http_client_thread` / `GeventServer::http_client_greenlet`
  — `HTTPSocket(...).process_request()` (server.py:447 / server.py:687; unit
  http-server — this is the "serve the application" todo).
- `ThreadedServer::http_server_thread` — systemd socket activation
  (inherited fd 3, server.py:463; needs libc/socket2).
- `ThreadedServer::reload` — `os.kill(pid, SIGHUP)` (server.py:649; needs the
  libc crate, not a dependency of this crate).
- `ThreadedServer::log_ormcache_stats` — `odoo.orm.cache.log_ormcache_stats`
  (server.py:523; unit orm-cache; also the SIGUSR1/SIGUSR2 arms of `run`).
- `GeventServer::process_limits` — `os.getppid` (libc) +
  `memory_info(psutil.Process)` (server.py:664/667) + the
  `os.kill(self.pid, SIGTERM)` suicide (server.py:674); the check itself is
  `process_limits_with`, tested.
- `GeventServer::start` — `serve_forever(stop_timeout=GEVENT_STOP_TIMEOUT)`
  (server.py:750; unit http-server) and socket activation-style fd handling
  n/a; the bind, port write-back and log are ported.

## Dropped (no Rust equivalent needed)
- `signal.SIGHUP = -1` Windows shim — `Signal::SigHup` exists as a handler
  key only; no listener is armed outside unix (the `SignalStreams` fields the
  Python source does not install stay `None`).
- `win32api.SetConsoleCtrlHandler` → `tokio::signal::windows::ctrl_c`
  (`arm_sigint`); posix SIGINT → `SignalKind::interrupt`.
- SIGXCPU listener — `SignalKind` has no cpu_limit constructor and the signal
  number needs libc; the handler logic (`signal_handler(SigXcpu)`) is ported
  and tested, no listener armed.
- `except SystemExit: raise` (cron_thread outer loop, GeventServer.start) —
  no SystemExit in Rust; a process exit bypasses the loops.
- `contextvars.Context().run(...)` around the request handlers — task-local
  contexts in Rust are per-task; nothing to propagate in this unit.
- `client.settimeout(5)` under test_enable and `server.settimeout(1)` —
  tokio sockets have no user timeout (socket2 not a dependency); the accept
  loop polls with a 1s `tokio::time::timeout`, which is the behavioural
  equivalent of the settimeout+accept timeout.
- `logging.shutdown()` in `ThreadedServer.stop` — the log crate has no
  shutdown step (synchronous handlers, nothing to flush).
- psutil children inventory in `ThreadedServer.stop` ("A child process was
  found, pid is %s, process may hang") — commented in place; no process
  metrics crate.
- gevent `GreenletExit` catch in `http_client_greenlet` — killed tokio tasks
  simply stop; the killed-connection warning is a comment for the http-server
  unit.
- `dumpstacks(thread_idents=[...])` — the port's `odoo_tools::misc::dumpstacks`
  has no thread filter (odoo-tools unit); called without arguments.
- `socket.create_server` backlog / `SO_REUSEPORT` / `dualstack_ipv6` knobs —
  tokio's `TcpListener::bind` exposes none of them (SO_REUSEPORT would need
  socket2); the AF_INET6-vs-AF_INET and `::` dual-stack choice is preserved
  through `bind_address`.
- `threading.Thread.join(0.05)` in `ThreadedServer.stop` — no timed join in
  Rust; busy-poll `is_alive` every 0.05s within the 1s budget (the Python
  source busyloops too).
- `ThreadPoolExecutor(max_workers=config.max_http_threads)` — a
  `tokio::sync::Semaphore` bounding the per-connection tasks; task names
  (`odoo.service.http.request`, cron/watchdog task names) live in the thread
  registry only — `tokio::task::Builder::name` is behind tokio_unstable.

## Deviations from the Python behaviour
- `CommonServer` is mirrored as the private-ish `CommonServerFields`
  (`app`, `interface`, `port`, `pid`, `logger`) so this unit compiles alone;
  the servers hold it as `common`. Replace with `crate::server::CommonServer`
  at integration (same attributes, same names).
- `signal_handler` returns a `SignalAction` (`Interrupt` = the Python
  `raise KeyboardInterrupt`, `Exit(code)` = `os._exit`) instead of raising;
  `run`'s wait loop performs them (`break` / `std::process::exit`).
  `process::exit` runs destructors where `os._exit` does not — semantically
  close enough for a forced shutdown.
- The `server_phoenix` global (server.py:1419) is re-declared here as
  `SERVER_PHOENIX` with accessors (unit service-server owns the original);
  tests reset it under a lock.
- `config['http_port'] = port` / `config['gevent_port'] = port` write-backs
  use `odoo::config::update_config` (the Rust global config is a typed
  struct, not a dict).
- Threads → tokio tasks (`cron_thread`, `httpd`, watchdog, request workers):
  the "daemon thread that never quits" is a spawned task; the main thread
  stays a real thread registered as `MainThread`. The thread table is a
  module-level registry standing for `threading.enumerate()`; entries for
  request tasks are freed by `drop_thread` (the `finally` of
  `http_client_thread`).
- `GeventServer.start` binds the listener eagerly and then `todo!()`s on the
  serve step — the Python source serves forever from there; the armed
  listeners (`SignalStreams::gevent`) are never driven until the http-server
  unit exists.
- `config()`-injected variants: `ThreadedServer::from_config`,
  `GeventServer::from_config`, `process_limit_with(config, ...)`,
  `process_limits_with(config, ...)` take an explicit `&Config` so the tests
  don't mutate the global configuration; the public entry points read
  `config::config()`.
- `set_limit_memory_hard()` (server.py:515/706, unit service-server) is
  deliberately a TODO(port) *comment*, not a `todo!()`: it sits on every
  startup path and would abort `start()`/`run()` wholesale. Restore the call
  at integration (same for the psutil children inventory in `stop`).

## Dependencies added
- none (used only `odoo`, `odoo-tools`, `tokio`, `futures`, `log` — all
  already declared in the crate's `Cargo.toml`).

## For the integrator
- Replace `CommonServerFields` with `crate::server::CommonServer`
  (unit service-server) as the `common` field of both servers; the field
  names (`app`, `interface`, `port`, `pid`, `logger`) match.
- Replace the local `SERVER_PHOENIX`/`server_phoenix()`/`set_server_phoenix`
  with the unit service-server global of server.py:1419.
- Wire `preload_registries` (under `Registry._lock`) in both `run`s, and the
  stop-branch test report (server.py:590).
- Wire `ThreadedServer::process_limit`:
  `process_limit_with(&config::config(), memory_info(...),
  &enumerate_threads(), time_now(), &thread_is_alive)`; same for
  `GeventServer::process_limits` (`process_limits_with(&config, Some(ppid),
  getppid(), memory)` + the `os.kill(self.pid, SIGTERM)` suicide). Both need
  a process-metrics crate (`sysinfo`/windows-sys) and libc for
  `os.getppid`/`os.kill` — none is a workspace dependency yet.
- `ThreadedServer::reload` needs `os.kill(pid, SIGHUP)` (libc).
- Wire the cron loop: `cron_database_list` (server.py:112) and
  `IrCron._process_jobs` (addon base); the LISTEN/NOTIFY wait
  (server.py:374) needs a raw-notification path — a sqlx `PgListener`
  through the pool would fit (sqlx is not a dependency of odoo-service).
- HTTP serving: `http_client_thread`/`http_client_greenlet` are the
  "serve the connection" todos (unit http-server), and
  `GeventServer::start` ends in the serve-loop todo; the
  `httpd_close_override` note in `start` (close → then `CommonServer::stop`)
  belongs to that unit's shutdown path.
- `log_ormcache_stats` (unit orm-cache) — the SIGUSR1/SIGUSR2 arms.
- Restore the two commented calls: `set_limit_memory_hard()` in both
  `start`s and the psutil children log in `ThreadedServer::stop`.
- `Application` (the `app` field type) is a `()` placeholder; unit http-server
  should provide the real application handle.
