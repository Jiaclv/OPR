# bus-tls-bus_dispatcher
- Crate: odoo_addon_bus (`crates/addons/bus/src/tools/orjson.rs`,
  `tools/misc.rs`, `tools/notifications.rs`, `websocket_protocol.rs`,
  `session_helpers.rs`, `bus_dispatcher.rs` and the tests submodule
  `bus_dispatcher/tests.rs`)
- Source: addons/bus/tools/orjson.py (16), tools/misc.py (45),
  tools/notifications.py (140), websocket_protocol.py (85),
  session_helpers.py (110), bus_dispatcher.py (584)
- Status: complete — every Python symbol is ported; the four `todo!()`s
  are the runtime seams listed below (threads, LISTEN/NOTIFY, async
  timers, one raw HMAC needing two crates).

## Ported
- tools/orjson.rs: `dumps` (compact json bytes via `Value::to_json`,
  which carries the `json_default` shapes) and `loads` (str/bytes →
  `Value`, errors as `OdooError`); tests for the compact separators and
  the round trip.
- tools/misc.rs: `tuplify` (list → tuple), `MAX_TRY_ON_POOL_ERROR`,
  `DELAY_ON_POOL_ERROR`, `JITTER_ON_POOL_ERROR` and `acquire_cursor(db,
  body)` — the `@contextmanager` ported as a body closure (retry loop
  over `db_connect(db).cursor()`, growing delay, final `PoolError` →
  `OdooError::internal("Failed to acquire cursor after 10 retries")`);
  tests for tuplify, the acquire path is `#[ignore = "needs PostgreSQL"]`.
- tools/notifications.rs: `json_dump`, `FETCH_MAX_ROWS = 2000`,
  `FETCH_MAX_BYTES = 1 MiB`, `NotificationBatch`
  (`notifications_by_channel`, `has_more`), `fetch_bus_notifications`
  (batches merged by channel), `fetch_bus_notification_batches` as the
  [`NotificationBatches`] handle with an async `next` (the Python
  generator): the channel collapsing (repeated channels → min
  last_fetched_id, extracted as `collapse_channels_by_last_fetched_id`
  for testability), the VALUES clause, the batch query (LIMIT
  max_rows + 1, the `octet_length` window, `LEAD`/`ROW_NUMBER`, the
  `position = 1 OR size <= max_bytes` cap), the `{"id", "message"}`
  notification dicts, `tuplify(orjson.loads(channel))` keys and the
  `min_id` progression. `NotificationsByChannel` is the insertion-ordered
  `defaultdict(list)`; `ChannelKey` is the channel map key. Tests:
  json_dump shapes, collapsing, key equality, the dict semantics, the
  batches over `Cursor::null` (single empty batch, then exhausted), the
  merged fetch, and a PostgreSQL-only placeholder for the
  `test_bus_fetch_limit` capping.
- websocket_protocol.rs: the `IntEnum`s `LifecycleEvent`, `Opcode`,
  `CloseCode`, `ConnectionState` as Rust enums with the same
  discriminants plus `from_u8`/`from_u16`/`as_u8`/`as_u16`; the
  exception classes as constructors on `OdooError::Internal` with
  `[bus.<ClassName>]` message tags and `is_*` predicates (`WebsocketException`
  base + `ConnectionClosed`, `InvalidCloseCodeException(code)`,
  `InvalidDatabaseException`, `InvalidStateException`,
  `InvalidWebsocketRequest`, `PayloadTooLargeException`,
  `ProtocolError`, and `RateLimitExceededException` — deliberately not
  part of the family predicate). Tests: predicates, the close-code
  message, every discriminant and the value round trips.
- session_helpers.rs: `_query_params_by_dbname` as a global
  `odoo_tools::lru::Lru` (8192) of `{query_params, registry_sequence}`,
  `_get_session_token_query_params` (cached registry-level shape keyed
  by dbname, invalidated through
  `SELECT MAX(id) FROM orm_signaling_registry`, the dynamic
  `res.users._get_session_token_query_params` call, the cached entry
  without `where`, the merged `res_users.id IN %s`), `check_sessions`
  (`session_store().refresh`, the uid-less sessions resolved directly,
  the query composed from the pieces, the `id` column index, the
  `str(key_tuple).encode()` mirror via `Value::py_repr()`, the HMAC and
  `consteq` check keyed by the given sid), `new_env` (lang stripped to
  null, `res.lang._get_code` when `set_lang`, the `default_env`
  installation). `sql_from_value` is the crossing-convention helper
  (see For the integrator). Tests: sql_from_value, check_sessions with
  uid-less/missing-on-disk sessions over `Cursor::null`, new_env's
  default-env bookkeeping (three environments, one transaction) with an
  explicit registry; the query-params shape and set_lang paths are
  `#[ignore = "needs PostgreSQL"]`.
- bus_dispatcher.rs (+ tests.rs): the DISPATCH FLOW comment, the retry
  constants, `get_reserved_cursor_ratio` (+ `RESERVE_CURSORS_RATIO`
  read once, `THREADED_POOL_SIZE = 1`), `DispatchState`, `ChannelTopic`
  (`MAX_HISTORY_SEC = 10.0`, `new`, `excluded_ids`, `_update_history`
  (insort by id, expired-prefix trim, `last_fetched_id` advance),
  `_forward_notifications` (serialize once, `InvalidStateException`
  swallowed per websocket), `dispatch_notifications` (waiting-room
  catch-up from each websocket's own id, `bisect_right` as
  `partition_point`, the `excluded_ids` filter, history update)),
  `StopEvent` (`set`/`is_set`/`wait(timeout)`), the pending dbname
  queue (`Mutex<VecDeque>` + `Condvar`, `get(timeout)`), `BusDispatcher`
  (`new`, `dispatch()` singleton, `is_alive`, `_ensure_started` (the
  evented/threaded pool_size computation), `_run_with_retry`
  (connection-error short-circuit, error + jittered wait),
  `queue_notified_channels` + `_parse_notify_payload` (the NOTIFY
  payload handling extracted from the listener loop: json parse,
  `tuplify`, `hash(channel)`-style hashability check, grouping by
  `channel[0]`, IDLE→QUEUED / IN_FLIGHT→DIRTY), `_listener_loop` (todo,
  see below), `run`, `_worker_loop` (queue get with POLL_TIMEOUT,
  empty-claim continue, `acquire_cursor` + kick + batch fetch/dispatch,
  `psycopg2.Error` → quick BATCH_RETRY_DELAY, `finally` release with
  `rollback = not success`), `_worker_run`, `subscribe` (waiting room +
  queue/dirty, subscription replacement, `_ensure_started` at the end),
  `unsubscribe`, `_queue_topic`, `_drop_topic_if_empty`, `_claim`
  (IN_FLIGHT + waiting-room snapshot swap), `_release_claims` (retained
  snapshot filtered by live subscriptions, promote vs restore, requeue
  on dirty/rollback), `_fetch` (+ `_fetch_parameters`: last fetched id
  vs min waiting id, the history exclusions), `_dispatch`,
  `_kick_invalid_sessions` (session collection over
  websockets ∪ snapshot, the `resolved_by_sid.get(session.sid)`
  resolution, close with SESSION_EXPIRED, unsubscribe, snapshot
  removal), `stop_event()`. Tests: history trim/advance semantics, the
  dispatch paths (waiting room, subscribers, exclusions, no-ops,
  closed-websocket skip), and the full state machine (subscribe →
  queue → claim → notify-dirty → release/rollback, subscription
  replacement, unsubscribe dropping topics, NOTIFY payload handling
  incl. malformed payloads, fetch parameter grouping, dispatch
  mapping, the pending queue, the stop event, the cursor-ratio env
  var) over a `MockWebsocket` implementing the `BusWebsocket` trait.

## Not ported (todo!() in code)
- `BusDispatcher::_listener_loop` — `LISTEN imbus` needs a PostgreSQL
  notification client; psycopg2's `conn.poll()`/`conn.notifies` +
  `selectors` have no equivalent in this crate's dependencies (sqlx's
  `PgListener` would be the port). The payload handling it drives is
  fully ported as `queue_notified_channels` (bus_dispatcher.py:314).
- `BusDispatcher::_ensure_started` — spawning the listener thread
  (`self.start()` → `run()`) and the `pool_size` `_worker_run` workers
  needs a task spawner (tokio is a dev-only dependency of this crate);
  the server unit starts `run()` / `_worker_run()` on its runtime. The
  pool-size computation and the "Bus: starting N dispatch workers" log
  are ported (bus_dispatcher.py:288).
- `stop_wait(seconds)` — `stop_event.wait(delay)` inside the async
  loops needs an async timer (tokio, dev-only); reached from
  `_run_with_retry` (ERROR_RETRY_DELAY + jitter) and `_worker_loop`
  (BATCH_RETRY_DELAY) (bus_dispatcher.py:312, 387).
- `hmac_sha256_hex(key, message)` — the raw
  `hmac.new(key, sid, hashlib.sha256).hexdigest()` of `check_sessions`
  needs the `hmac` + `sha2` crates; they exist as workspace
  dependencies but are not in `crates/addons/bus/Cargo.toml` and this
  unit must not edit it. The `misc.hmac` helper is scoped (it signs
  `repr((scope, message))`) and does not match the raw HMAC
  (session_helpers.py:90).

## Dropped (no Rust equivalent needed)
- `time.sleep(0)` cooperative yields in `acquire_cursor` (before each
  attempt and in the `finally`) — no cooperative scheduler here; the
  cursor is released by dropping it.
- `_lock_for_db` and the per-database `threading.Lock`s
  (`_lock_by_dbname` WeakValueDictionary) — one dispatcher-wide
  `Mutex<DispatcherState>` (every critical section is short and never
  awaits); the lock map itself disappeared with the per-db locks.
- `CommonServer.on_stop(stop_event.set)` — the server unit must call
  `bus_dispatcher::stop_event().set()` on shutdown.
- The `threading.Thread` inheritance of `BusDispatcher` — the object
  keeps `run`/`_worker_run` as the loop bodies the server starts;
  `is_alive` mirrors the started flag of `_ensure_started` (the port
  does not own its threads).
- `queue.Queue`/`threading.Event` — `PendingQueue`
  (`Mutex<VecDeque>`+`Condvar`) and `StopEvent`
  (`Mutex<bool>`+`Condvar`) with the same blocking semantics.
- The `_websockets` frozenset trick ("frozen so `_dispatch` can iterate
  while `unsubscribe` removes") — the port reads the websocket map
  under the topic mutex and clones the handles it sends to.
- Python's `KeyError`/`IndexError`/`TypeError` shapes on malformed
  notifications/channels — `notification_id` and
  `_parse_notify_payload` fail with clear messages/warnings instead.

## Deviations from the Python behaviour
- **Websocket boundary (`Arc<dyn BusWebsocket>`)**: the dispatcher
  cannot name the `Websocket` type of the unit bus-tls-websocket, so
  the seven attribute/method accesses it makes (`_db`, `_session`
  read/write, `state`, `close`, `send`) are the `BusWebsocket` trait;
  handles cross as `Arc<dyn BusWebsocket>` and their identity (dict
  keys, `WeakValueDictionary`-free maps) is the Arc pointer
  (`WebsocketKey`, `ChannelTopic` sets hash the pointer).
- **Channel map keys**: `ChannelKey` keys the notifications by channel
  by the canonical `json_dump` of the tuplified channel (Python dicts
  key by the tuple itself). Equal exactly when the tuplified channels
  are equal for the bus channels (both sides are `json_dump` round
  trips); two channels that differ only in dict-key order would hash
  differently — channels are tuples of scalars in tree.
- **SQL composition**: the queries of `check_sessions` and
  `fetch_bus_notification_batches` are composed positionally
  (`SQL::format`) where Python uses named placeholders
  (`SQL("... %(select)s ...", **params)`) — same rendered SQL, the
  placeholder order is values/min_id/ignore_ids/max_rows×2/max_bytes
  and select/from/joins/where/group_by.
- **`registry_of`**: Python's `Environment(cr, ...)` resolves
  `Registry.registries[db_name]` and raises when the database is not
  loaded; the port looks the registry up in `Registry::all()` and
  errors likewise (`Registry::get_or_new` would start a module load,
  which the Python `Environment` never does).
- **Session-token key rendering**: `str(key_tuple).encode()` is
  `Value::py_repr().into_bytes()` (for tuples Python's `str` renders
  the elements through `repr`). Rust-internal compatibility: the
  `res.users` port must use `py_repr` too; a datetime column renders
  as a server-format string instead of Python's
  `datetime.datetime(...)` repr, so tokens are not cross-compatible
  with a Python server sharing the database.
- **`new_env` without a user**: `Environment(cr, None, ctx)` becomes
  `Environment::without_user` (uid 0); `su` follows
  `uid == SUPERUSER_ID` like Python's default. `new_env` gained the
  `new_env_with_registry` shape (the registry lookup is `registry_of`)
  — the public signature is unchanged.
- **`acquire_cursor` sleeps**: `std::thread::sleep` (blocking, in an
  async fn) and the retry jitter comes from the wall clock (nanos
  modulo the span) because `rand` is not a crate dependency —
  gevent-yielding `time.sleep` and `random.uniform` stand-ins. The
  warning formats the default with `{:.6}` for Python's `%f`.
- **`odoo.evented`** is mapped onto `config().gevent_enable` (the
  closest config flag the port has).
- **`_parse_notify_payload`** treats a dict payload as malformed
  (Python would iterate its keys) — an imbus payload is always a list.
- **ChannelTopic state fields** live behind a per-topic mutex
  (`ChannelTopic::lock`) where Python mutates the attributes under the
  database lock; the worker-owned fields (`_history`,
  `_last_fetched_id`, `_waiting_room_snapshot`) are only touched by
  the owning worker between claim and release, as in Python.
- **Extracted helpers** (same logic, testable without a database):
  `collapse_channels_by_last_fetched_id` (the generator prelude),
  `_parse_notify_payload` + `queue_notified_channels` (the listener
  loop body), `_fetch_parameters` (the `_fetch` prelude).
- `_update_history` follows the code, not the docstring example: the
  prefix scan stops at the first non-expired entry, so a freshly
  dispatched (fresh-timestamp) id blocks the trim at its position —
  the tests encode exactly that.

## Dependencies added
- none to any Cargo.toml (not allowed for a unit). Needed from the
  integrator in `crates/addons/bus/Cargo.toml`:
  `sha2` + `hmac` (both already in `[workspace.dependencies]`) for
  `session_helpers::hmac_sha256_hex`; optionally `rand` (uniform retry
  jitter) and `tokio` (async sleeps and task spawning) — currently
  worked around, see the todos.

## For the integrator
- **`BusWebsocket` trait** (bus_dispatcher.rs): the unit
  bus-tls-websocket implements it for its `Websocket` and hands
  `Arc<dyn BusWebsocket>` to `BusDispatcher::dispatch().subscribe(..)`
  / `.unsubscribe(..)`; `db()` ↔ `_db`, `session()`/`set_session()` ↔
  `_session`, `state()` ↔ `state`, `close(code)` ↔ `close`,
  `send(payload, opcode)` ↔ `send` (raises the
  `InvalidStateException` tag "Trying to send a frame on a closed
  socket", recognized by `is_invalid_state`).
- **Server wiring**: start `BusDispatcher::dispatch().run()` (the
  listener) and the computed `pool_size` × `_worker_run()` as tasks on
  the server runtime (the pool-size logic lives in
  `_ensure_started`), call `bus_dispatcher::stop_event().set()` on
  shutdown (`CommonServer.on_stop`), and replace `stop_wait`'s `todo!`
  with a real async sleep (tokio).
- **`res.users._get_session_token_query_params`** (the base/web
  res.users units): return the SQL pieces across the dynamic call as
  `{"query": <code with %s>, "params": [...]}` objects — exactly
  `SQL::sql_tuple()` — so `session_helpers::sql_from_value` rebuilds
  them; nested SQL is spliced into the query text at construction, as
  `SQL::format` does. `_session_token_hash_compute` must render the
  key tuple with `Value::py_repr()` to match `check_sessions`.
- **`models/bus.rs` seams**: replace its `json_dump` `todo!` with
  `crate::tools::notifications::json_dump(&Value) -> OdooResult<String>`
  and its `_poll` body with `fetch_bus_notifications(&cr,
  &[(last, channels)], &ignore_ids)`; the NOTIFY payloads it produces
  are `json_dump`ed channel lists that `queue_notified_channels`
  consumes.
- **Dynamic calls this unit relies on at runtime** (all through
  `Records::call`, nothing to rewrite): `res.users._get_session_token_query_params`
  (via `registry_of`, erroring when the registry is not loaded),
  `res.lang._get_code`.
- The tests' `MockWebsocket`/`test_dispatcher` fixtures are
  `#[cfg(test)]` only; the real websocket port replaces them at
  integration, no wiring needed. `test_stop_event_is_global` leaves
  the process-wide stop event set (Python's `Event` has no `clear`
  in the port's API surface).
