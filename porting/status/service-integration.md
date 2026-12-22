# service-integration
- Crate: odoo-service (crate-level integration pass)
- Source: odoo/service/*.py, odoo/cli/*.py (integration of the seven units:
  service-rpc / service-server / service-threaded / service-workers /
  cli-base / cli-db / cli-dev against the committed odoo-http,
  odoo-modules and the integrated odoo-orm)
- Status: complete (every call site whose target has landed is wired; the
  remaining `todo!()`s are the contract gaps / no-equivalent items below)

## Ported
Call sites wired (file → what):

### RPC layer
- model.rs → `odoo_orm::models_access::get_public_method` (the local copy of
  `service-rpc/model.rs` is gone; the canonical check is re-exported at
  `model::get_public_method`).
- model.rs `execute_cr` → `odoo_http::retrying::retrying` around
  `execute_cr_call` (close_on_commit=False, the Python default), then
  `execute_cr_after`; the `rpc_model_method` write also goes to the
  `server_log` task-local (`odoo_http::server_log::set_rpc_model_method`,
  model.py:104).
- model.rs → `impl odoo_http::router::RpcServices for ModelRpcServices`
  (delegates to its `call`); `cli_command::main` registers it with
  `odoo_http::router::set_rpc_services` before dispatching any command.
- model.rs `db` service arm → the ValueError of router.py:143: Odoo 20 has no
  `db` RPC service (odoo/service/__init__.py imports only common/model/
  server; dispatch_rpc accepts `object`/`common` only — verified in the
  Python source tree). Test updated accordingly; the two `call_kw` tests
  that expected the orm-records shim's `todo!` panic now assert the real
  dynamic calls (the ORM integration landed).
- server.rs `start` → `odoo_http::router::root()` as the `App` (the opaque
  `App(Arc<dyn Any>)` stand-in is now `Arc<odoo_http::router::Application>`),
  the threaded branch runs the real `ThreadedServer::run` of
  server_threaded.rs, and the server start path is reachable end to end
  (`cli_server::start_server` → `crate::server::start`).
- server.rs `list_dbs_force` → `odoo_modules::db::list_dbs(true)`;
  `cron_database_list` is async now (the DB helper of the port is async);
  `cron_database_list_with` takes a generic boxed-future closure (the tests
  and WorkerCron::process_work updated).
- server.rs `load_openerp_module` → `odoo_modules::module::load_openerp_module`.
- server.rs `log_ormcache_stats` seams → `odoo_orm::cache::log_ormcache_stats()`
  (the SIGUSR1/2 arms of PreforkServer).
- server.rs `set_limit_memory_hard` → real `libc::getrlimit/setrlimit(RLIMIT_AS)`
  on Linux.
- server.rs `_reexec` → `libc::signal(SIGHUP, SIG_IGN)` across the spawn (the
  child inherits the ignored disposition like execve keeps it).
- server.rs `restart` → `libc::kill(pid, SIGHUP)` (unix).

### Prefork server / workers
- server/prefork.rs `worker_spawn` → the real re-exec spawn: the parent
  spawns `current_exe --worker=<http|cron>` with the stripped argv, a
  per-worker heartbeat listener and the parent pid in the environment; the
  listening socket crosses the spawn through `ODOO_HTTP_SOCKET_FD`
  (FD_CLOEXEC cleared via `libc::fcntl`, unix). `os.fork()` is posix-only in
  the Python source, so the Windows build keeps a `todo!` there.
- server/heartbeat.rs (new file) → the cross-process watchdog IPC: the
  parent listens on an ephemeral loopback port per worker
  (`heartbeat::listen`), the re-executed worker connects at startup
  (`heartbeat::connect`, `ODOO_WORKER_HEARTBEAT`) and sends one byte per
  watchdog ping (`Worker::heartbeat_ping` from `worker_beat`); the parent's
  reader task (`heartbeat::serve`) forwards the bytes into the worker
  handle's `SignalPipe`, which `PreforkServer::sleep` already selects on
  (Python: `os.fork` shares the pipe; the port replaces it with the
  connection). The reader sets the accepted listener non-blocking before
  `from_std` (a blocking accept would stall the runtime thread — caught by
  the loopback round-trip test).
- server/prefork.rs `worker_kill` → `libc::kill(pid, sig)` for every signal
  (the graceful SIGINT/SIGTERM/SIGQUIT arms included; ESRCH → worker_pop);
  the Windows arm keeps the Child-handle kill (os.kill on Windows
  terminates the process).
- server/prefork.rs `fork_and_reload` → the port keeps the listening socket
  open across the hand-over (fcntl FD_CLOEXEC cleared, ODOO_HTTP_SOCKET_FD +
  ODOO_READY_SIGHUP_PID exported), kills the gevent servers (no SO_REUSEPORT
  in the port), spawns the new server with SIGHUP ignored, then waits for
  its ready SIGHUP up to 60s and returns `max(elapsed, 0.1)` — the Python
  fork's waiting child becomes this process (deviation documented in the
  doc comment). Windows keeps a `todo!` (fcntl/SIGHUP are posix).
- server/prefork.rs `run` → `os.kill(int(ODOO_READY_SIGHUP_PID), SIGHUP)` via
  libc (the int() ValueError propagates like the Python source).
- server_workers.rs `WorkerHTTP::process_request` →
  `tokio::spawn(odoo_http::server::HTTPSocket::new(client, addr)
  .process_request())` (the serve step of unit http-server; the worker loop
  keeps accepting).
- server_workers.rs `Worker::setproctitle` → Dropped to a debug log (no
  process-title API in std, no setproctitle dependency).
- server_workers.rs `getppid` / `current_process_memory` → the shared
  `crate::server::os_getppid` / `current_process_memory` helpers: libc
  `getppid` on unix; the memory read is psutil's own /proc/self/statm vms
  read on Linux, the other platforms keep the todo (see Not ported).
- server_workers.rs `os_nice` → `libc::nice(10)`; `update_rlimit_cpu` →
  `libc::getrusage(RUSAGE_SELF)` + `getrlimit/setrlimit(RLIMIT_CPU)` with
  `int(cpu_time + limit_time_cpu)` as the soft limit.
- server_workers.rs `WorkerCron::process_work` → `cron_database_list().await`
  (the `_process_jobs` dynamic call was already real).
- server_workers.rs `run_worker_entry` (new) → the `--worker=<http|cron>`
  child entry point: parses the configuration like any command, rebuilds
  `PreforkServer::new(root)`, adopts `ODOO_HTTP_SOCKET_FD` (http worker),
  connects the heartbeat and the parent pid, runs the worker and returns its
  exit code (the Python `exit()` / `SystemExit(1)` arm, with the critical
  log of the Python source). `cli_command::main` intercepts `--worker=`
  before the command dispatch.
- server.rs new `os_getppid` / `current_process_memory` helpers shared by the
  workers and the threaded/gevent servers.

### Threaded / gevent servers
- server_threaded.rs `ThreadedServer::run` / `GeventServer::run` →
  `crate::server::preload_registries(...)` (the `Registry._lock` global has
  no equivalent to hold across the await — noted below).
- server_threaded.rs `ThreadedServer::log_ormcache_stats` →
  `odoo_orm::cache::log_ormcache_stats()`.
- server_threaded.rs `_run_cron` → `cron_database_list().await` and the
  `ir.cron` `_process_jobs` dynamic call over a SUPERUSER environment (the
  same by-name convention as WorkerCron::process_work); the LISTEN/NOTIFY
  wait stays a `todo!` (below).
- server_threaded.rs `http_client_thread` / `http_client_greenlet` →
  `tokio::spawn(HTTPSocket::new(client, address).process_request())`.
- server_threaded.rs `http_server_thread` → the socket-activation branch
  adopts fd 3 (`std::os::fd::FromRawFd`, unix) and logs the activation line.
- server_threaded.rs `ThreadedServer::process_limit` /
  `GeventServer::process_limits` → the real `_with` calls driven by
  `current_process_memory()` / `os_getppid()`; the gevent suicide
  (`os.kill(self.pid, SIGTERM)`) is the libc kill; `GeventServer::watchdog`
  reads `os.getppid()` into `self.ppid`.
- server_threaded.rs `ThreadedServer::reload` → `libc::kill(pid, SIGHUP)`
  (unix; Windows keeps the todo).
- server_threaded.rs `GeventServer::start` →
  `odoo_http::server::serve(listener)` (the axum serving loop over the bound
  listener; the stop_timeout / GreenletExit / httpd_close_override shutdown
  machinery is the serve loop's, noted below).
- server_threaded.rs `ThreadedServer::start` / `GeventServer::start` → the
  commented `set_limit_memory_hard()` calls restored (the rlimit is real
  now).

### CLI
- cli_command.rs `main` → installs `odoo_orm::addon::set_module_loader(Arc::new(odoo_modules::loading::ModuleLoaderImpl))`
  (once — re-installing panics by design) and `set_rpc_services` before the
  dispatch, and intercepts the hidden `--worker=` entry; new
  `block_on_modules` helper (the `block_on_loading` pattern) for the
  non-Send odoo-modules futures.
- cli_server.rs `create_empty_database_and_enable_base` →
  `odoo_modules::db::_create_empty_database` with the two Python arms
  (DatabaseExists = the `UserError` of `database_exists_error` → pass;
  `psycopg2.errors.InsufficientPrivilege` = SQLSTATE 42501 → the info log);
  `config.init.push("base")` on success.
- cli_server.rs `start_server` → `crate::server::start(preload, stop)`
  (errors exit 1, the traceback of the Python source).
- cli_start.rs `create_empty_database_and_enable_base` → the same call,
  DatabaseExists is a pass, other errors are the
  "Could not create database `%s`. (%s)" SystemExit message.
- cli_neutralize.rs → `odoo_modules::neutralize::get_installed_modules` /
  `get_neutralization_queries` (the BEGIN/queries/COMMIT print) /
  `neutralize_database`; the `with cursor:` commit-on-success/rollback
  wrapper added.
- cli_duplicate.rs → `Registry::get_or_new` + cursor + `Environment::new`
  (SUPERUSER, `{'active_test': False}`) + the `Duplicate.duplicate` filter
  (`env.try_model`, `_transient`/`_abstract` on the registry class) + the
  `with cursor:` commit wrapper; the `duplicate_models` call itself stays a
  `todo!` (below). The threading attributes the Python `duplicate_models`
  reads are passed as explicit arguments in the port.
- cli_i18n.rs → `get_module_path` → `odoo_modules::module::get_module_path`
  (a missing module is the Python `TypeError` of `Path(False, 'i18n')`),
  `load_language` → `odoo_modules::translate_io::load_language`,
  `translation_importer_load_save` →
  `odoo_modules::translate_io::importer::TranslationImporter::new/load/save`
  (verbose=True, the file bytes via `TranslationSource::named`, the
  extension as fileformat, `save(overwrite, false)`), `trans_export` → the
  `TranslationModuleReader`/`TranslationFileWriter` composition (the two
  halves split so the `&mut dyn Write` never crosses an await — Send).
- cli_upgrade_code.rs `initialize_sys_path` →
  `odoo_modules::module::initialize_sys_path()` +
  `config.addons_path = odoo.addons.__path__` (the resolved addons paths).
- cli_db.rs → `report_configuration` (crate::cli_server), `_exit_if_exists`
  (`db::exist`/`db::drop`), `init` (`db::create`), `load` both branches
  (`db::restore`; the URL branch writes the fetched bytes to a temporary
  file first and removes it after — `restore` takes a dump path in the
  port), `dump` both branches (`db::dump`, driven through
  `block_on_modules` because the `&mut dyn Write` future is not Send),
  `duplicate` / `rename` / `drop` (`db::duplicate/rename/drop`).
- cli_module.rs → `get_module_path` / `_get_module_names`
  (`initialize_sys_path` + the truthiness of the path), the
  `installable_modules.mapped("name")` set and the `--outdated` filter (the
  per-record field reads of the recordset, versions compared with
  `odoo::parse_version::parse_version`), `_force_demo` →
  `odoo_modules::loading::force_demo` (through `block_on_modules`: the
  loading/convert future is not Send).
- cli_shell.rs → `report_configuration` (crate::cli_server) and
  `start_server` → `crate::server::start(None, true)`.

## Not ported (todo!() in code)
- common.rs `exp_authenticate_with_cursor` — `Environment(cr, None, {})`:
  the port's environment uid is `i64`, a None uid is not representable
  (unit orm-core; the `env.transaction.default_env = env` setter is a
  second gap — see For the integrator). The Python body is spelled out in
  the doc comment.
- model.rs `execute_cr` — `env.transaction.default_env = env` (model.py:100):
  the port's Transaction auto-installs the FIRST non-public environment of
  the transaction as default_env, so the superuser env of `dispatch` wins
  where Python makes the caller's env the default; an explicit setter is
  still missing (unit orm-core).
- server.rs `preload_registries`' profiler gate (ODOO_PROFILE_PRELOAD) —
  `odoo_tools::profiler::Profiler::start/end` are themselves `todo!()`
  (frame capture, unit tools-g).
- server.rs `test_report_failed` (the config['test_enable'] post-install
  suite) — `odoo.tests.loader` (unit tests-core) and
  `registry._assertion_report` (orm-registry) are not reachable from this
  crate; the `set_test_loader` hook of odoo-modules needs its
  implementation (see For the integrator).
- server.rs `set_registries_count` / server_workers.rs
  `set_registries_count_cron` — `Registry::registries()` (the LRU) is
  `pub(crate)` in odoo-orm: no setter for `Registry.registries.count`
  (unit orm-registry).
- server.rs `CommonServer::close_socket` — a listening socket cannot be
  shut down through the std/tokio API (sockets close on drop).
- server.rs `FSWatcherBase::handle_file` after the read — the Python
  `compile(source, path, 'exec')` validity check has no interpreter.
- server/watchdog.rs `FSWatcherWatchdog::{start,stop}` /
  `FSWatcherInotify::{run,start,stop}` — need the `notify` crate (not a
  workspace dependency) and the addons paths.
- server.rs threaded `run`'s stop-branch test report — odoo.tests.result +
  Registry.registries (same units as test_report_failed).
- server/prefork.rs `gevent_spawn` — gevent is dropped (tokio).
- server/prefork.rs `stop_workers_gracefully`'s `!is_main_server` branch —
  `psutil.Process(pid).is_running()` needs a process-metrics crate
  (unreachable today: the reload child of the Python fork does not exist in
  the port's design).
- server/prefork.rs `worker_spawn` on Windows — `os.fork()` is posix-only in
  the Python source (AttributeError there); the port's re-exec design is
  implemented on unix only.
- server/prefork.rs `fork_and_reload` on Windows — fcntl/SIGHUP are posix.
- server/prefork.rs `listener_from_env` / `listener_from_socket_activation`
  on Windows — the fd API is unix.
- server_workers.rs `current_process_memory` off Linux — needs sysinfo /
  windows-sys (the Linux build reads /proc/self/statm like psutil).
- server_workers.rs `pg_notifies` / `poll_pg_connection` — the sqlx
  simple-query cursor gives no LISTEN/NOTIFY access; until odoo::sql_db
  grows a notification path, a spawned cron worker exits with an error on
  its first beat (the parent respawns it — loud, honest).
- server_threaded.rs `_run_cron`'s LISTEN/NOTIFY wait — same sqlx gap.
- server_threaded.rs `ThreadedServer::reload` on Windows — os.kill + the
  SIGHUP shim.
- server_threaded.rs `GeventServer::process_limits`' suicide on Windows —
  `os.kill(self.pid, SIGTERM)` has no std API there (unix is wired).
- cli_duplicate.rs `duplicate` — `odoo_tools::duplicate::duplicate_models`
  needs a `DuplicateEnv`/`DuplicateModel`/`DuplicateField` adapter over
  `odoo_orm::Environment` / `ModelClass` (unit odoo-orm; everything around
  it — registry, cursor, env, model filter, flush — is real).
- cli_upgrade_code.rs `run_script` — upgrade scripts are Python files (no
  interpreter in the port; decide whether to shell out to python3).
- cli_shell.rs `Console::interact`, the piped-script `exec` branch and the
  ipython/ptpython/bpython interfaces — no Python interpreter / line editor
  (the namespace is ready in `LocalVars`).

## Dropped (no Rust equivalent needed)
- `odoo.service.db` (the `db` RPC service: exp_db_exist, exp_create_database,
  ...) — the service does not exist in Odoo 20: odoo/service/ contains only
  common.py, model.py, server.py, __init__.py, and router.py's dispatch_rpc
  raises ValueError for anything but `object`/`common`. The old todo was
  replaced by that ValueError.
- `Worker::setproctitle` — the process title is a debug log line (no
  process-title API in std; the setproctitle crate is not in the
  workspace).
- `_reexec`'s DEBUGPY_RUNNING supervisor — Python-debugger machinery
  (already dropped by service-server).
- The `atexit` pidfile removal and other cli-base drops — unchanged from the
  unit status files.

## Deviations from the Python behaviour
- `cron_database_list` is `async` (list_dbs is a database read in the port;
  PORTING_GUIDE §11). Python's is sync over the blocking cursor.
- The worker heartbeat is a loopback TCP connection instead of the forked
  child's shared pipe: one ephemeral listener per worker, one byte per ping,
  forwarded into the same `SignalPipe` the parent selects on. A hung worker
  stops pinging exactly like a hung forked child.
- `Worker.ppid` is set from `ODOO_WORKER_PPID` by the child entry point
  (Python: `os.getpid()` of the parent image before `os.fork()`); a worker
  constructed outside the entry point keeps its own pid as the default.
- `WorkerHTTP::process_request` spawns the serve task and counts the
  request as accepted; Python increments `request_count` after the serve
  returned. This keeps the worker loop accepting (a slow connection must
  not stop the watchdog pings).
- `fork_and_reload` does not fork: this process keeps the listening socket,
  spawns the new server as a child, waits for its ready SIGHUP and drains
  the workers itself. Python's parent re-execs (image replaced) and a
  forked child drains through psutil; the port converges on the same
  observable end (old workers drained, new server on the inherited socket)
  without a second image.
- The threaded mode of `start()` returns through `ThreadedServer::run`
  (whose `http_server_thread` binds and serves via the HTTPSocket tasks) —
  `server` global stays unset in that mode, like Python before
  `server.run`.
- `run_cron`'s `_process_jobs` is called through a SUPERUSER environment
  built on the cron cursor (the dispatch vehicle); the method opens its own
  registry, like the Python classmethod.
- `http_client_thread` frees its thread-registry entry when the serve task
  is STARTED (the task owns the stream); Python frees it in the `finally`
  after the request.
- `duplicate_models`' threading-attribute hand-off becomes explicit
  `cr`/`env` arguments (the port already modelled it that way in odoo-tools).
- cli_db's URL `load` writes the fetched dump to a temporary file (the
  port's `restore` takes a path, Python's takes the bytes).
- cli_shell's `init` is async (server.start is async in the port).
- The commands' boxed futures are `Send` (the cli-base contract); the
  odoo-modules calls whose futures are not Send (`force_demo`, `db::dump`)
  are driven to completion in place with `block_on_modules`
  (`block_in_place` + `Handle::block_on` — the multi-thread runtime of
  odoo-server is assumed, like odoo-modules' own `block_on_loading`).
- `block_on_modules` installs the module loader / rpc services in
  `cli_command::main` before the dispatch: a command that never went
  through `main` (a library caller of `crate::server::start`) does not get
  them — call `main` (the odoo binary does).

## Dependencies added
- `libc = "0.2"` in crates/core/odoo-service/Cargo.toml (missing from
  [workspace.dependencies]; used for os.kill / getppid / nice / getrusage /
  setrlimit / fcntl / signal — the process APIs of service/server.py). The
  scratch unit harness `porting/tmp/units/service-integration/Cargo.toml`
  was given the same line by hand.

## For the integrator
- **odoo-server (the binary)**: `cli_command::main` installs the module
  loader and the RPC services, but `set_addon_registry` and
  `set_test_loader` need functions odoo-service cannot depend on:
  `odoo_modules::module::set_addon_registry(<fn() -> Vec<AddonDef> from
  odoo-addons>)` and `odoo_modules::loading::set_test_loader(<impl over
  odoo.tests.loader, unit tests-core>)` should be installed next to them —
  in `crates/core/odoo-server/src/main.rs` (or make odoo-addons a
  dependency of odoo-service). Until the addon registry is installed,
  `load_server_wide_modules` fails for `base`/`web` at server start.
- **odoo-orm** — done by the lead on 2026-12-22: (1) `Transaction::set_default_env(&env)` is the `default_env` setter `execute_cr` / `exp_authenticate_with_cursor` needed; (2) `Environment(cr, None, {})` is `Environment::without_user(cr, context, registry)` (the port's uid is an `i64`; `NO_USER_ID = 0` is Python's falsy `None` uid); (3) `Registry::registries_count()` / `Registry::set_registries_count(size)` are the LRU count getter/setter of server.py:1503/1395/1508. The three call sites here no longer `todo!()`. Still open: (4) `DuplicateEnv`/`DuplicateModel`/`DuplicateField` adapters over `Environment`/`ModelClass` for `odoo_tools::duplicate::duplicate_models`.
- **odoo::sql_db**: a LISTEN/NOTIFY path (sqlx `PgConnection::
  next_notifications`) to clear `pg_notifies` / `poll_pg_connection` /
  `_run_cron`'s wait — until then a spawned cron worker errors per beat.
- **odoo-tools**: `Profiler::start/end` (unit tools-g) to unlock the
  ODOO_PROFILE_PRELOAD gate of `preload_registries`; `memory_info` of
  osutil for the off-Linux process memory.
- **odoo-tests** (unit tests-core): implement odoo-modules'
  `TestLoader` (`run_module_suite` = make_suite + run_suite + report
  update) and install it — that also unlocks `test_report_failed` here.
- **odoo-http / odoo (base)**: the other `server_log` task-local writers
  the Python source has are not this crate's: `add_query_time` belongs to
  the base crate's Cursor (sql_db.py:435), `set_cursor_mode` /
  `set_req_ident` to router.rs (router.py:421-434/542 — dropped there with
  the thread globals). `set_rpc_model_method` is wired (model.rs).
- **registry signaling → routing maps**: wire
  `registry.signal_changes`/`setup_signaling` to
  `odoo_http::server::clear_routing_maps` (http-server's list).
- **Windows**: `ThreadedServer::process_limit` panics at the first limit
  beat through `current_process_memory`'s todo (psutil works there in
  Python); `restart`, `reload`, the reload handshake and the prefork server
  are unix-only here (os.fork is posix-only in Python too, but
  process_limit is not).
