//! Port of `odoo/addons/bus/bus_dispatcher.py` (unit
//! bus-tls-bus_dispatcher).
//!
//! The notification dispatcher: a listener receives the `NOTIFY imbus`
//! payloads, workers fetch the pending notifications of the subscribed
//! channels (`bus_bus` table) batch by batch and forward them to the
//! websockets, with a per-topic catch-up window and safety history.
//!
//! DISPATCH FLOW
//!
//! ```text
//!    +--------------+      +---------------------------+        +----------------------+
//!    |    NOTIFY    | ---> |      BUS DISPATCHER       | <------| SUBSCRIBE (catch-up) |
//!    +--------------+      +-------------+-------------+        +----------------------+
//!                                        |
//!                        +---------------+---------------+
//!                        |               |               |
//!                        v               v               v
//!                   [IN_FLIGHT]    [QUEUED/DIRTY]     [IDLE]
//!                        |               |               |
//!                        v               v               v
//!                    SET DIRTY      DO NOTHING       SET QUEUED
//!                                                        |
//!                               +------------------------+
//!                               |
//!                               v
//!                     +-----------------------+
//!   +---------------> | _pending_dbname_queue |
//!   |                 +-----------+-----------+
//!   |                             ^
//!   |                             |
//!   |      +---------------------------------------------+
//!   |      |                    WORKER                   |
//!   |      | - Claim pending topics for the db,          |
//!   |      |   SET IN_FLIGHT, snapshot waiting room.     |
//!   |      | - Kill invalid sessions.                    |
//!   |      | - Fetch notifications (including catch-up   |
//!   |      |   for the waiting room), batch by batch.    |
//!   |      | - Dispatch each batch to subscribers and to |
//!   |      |   the waiting room.                         |
//!   |      | - Promote waiting room to full subscribers. |
//!   |      +----+------------------------------+---------+
//!   |           |                              |
//!   +<-----[FAILURE]                     [SUCCESS]
//!   |        Rollback                          |
//!   |                                          v
//!   |                     .               [DIRTY?]
//!   |                                    /       \
//!   |                                  YES        NO
//!   |                                   |          |
//!   |                                   v          v
//!   |                              SET QUEUED   SET IDLE
//!   |                                   |
//!   +-----------------------------------+
//! ```
//!
//! Conventions (see the status file):
//! - the websockets the dispatcher talks to cross the unit boundary as
//!   `Arc<dyn BusWebsocket>` handles — the unit bus-tls-websocket
//!   implements the trait for its `Websocket`;
//! - one dispatcher-wide lock replaces the Python per-database locks (the
//!   mutation sections are short and never await);
//! - the Python background threads (`threading.Thread`, the queue, the
//!   `stop_event` waits) belong to the server's task runtime — the loops
//!   are ported, their start and their async waits are the seams listed
//!   in the status file.

#[cfg(test)]
#[path = "bus_dispatcher/tests.rs"]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use odoo::config::config;
use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_http::session::Session;

use crate::session_helpers::check_sessions;
use crate::tools::misc::{acquire_cursor, tuplify};
use crate::tools::notifications::{
    ChannelKey, NotificationBatch, NotificationBatches, NotificationsByChannel,
    fetch_bus_notification_batches,
};
use crate::tools::orjson;
use crate::websocket_protocol::{CloseCode, ConnectionState, Opcode, is_invalid_state};

/// `_logger = logging.getLogger(__name__)`.
const LOGGER_NAME: &str = "odoo.addons.bus.bus_dispatcher";

/// Delay before retrying a failed notification batch (`BATCH_RETRY_DELAY`),
/// seconds.
pub const BATCH_RETRY_DELAY: f64 = 5.0;
/// Base delay before retrying after an unexpected error in the
/// worker/dispatcher loop (`ERROR_RETRY_DELAY`), seconds.
pub const ERROR_RETRY_DELAY: f64 = 20.0;
/// Maximum random delay added to retries to avoid synchronized retries
/// (`ERROR_RETRY_JITTER`), seconds.
pub const ERROR_RETRY_JITTER: f64 = 10.0;
/// How long (in seconds) the listener blocks waiting for a NOTIFY or a
/// worker blocks waiting for the queue (`POLL_TIMEOUT`).
pub const POLL_TIMEOUT: f64 = 50.0;

/// Cursors reserved for incoming websocket connections or other gevent
/// users (`BusDispatcher.RESERVE_CURSORS_RATIO`, read at import time in
/// Python).
pub static RESERVE_CURSORS_RATIO: LazyLock<f64> =
    LazyLock::new(|| get_reserved_cursor_ratio(0.3));

/// Unlike gevent's coroutines, OS threads are expensive. Threaded server
/// should only be used for development: use a fixed, small size
/// (`BusDispatcher.THREADED_POOL_SIZE`).
pub const THREADED_POOL_SIZE: i64 = 1;

/// `get_reserved_cursor_ratio(default=0.3)` (bus_dispatcher.py:241).
pub fn get_reserved_cursor_ratio(default: f64) -> f64 {
    match std::env::var("ODOO_BUS_RESERVE_CURSORS_RATIO") {
        Ok(raw) => match raw.parse::<f64>() {
            Ok(ratio) => ratio,
            Err(_) => {
                // `_logger.warning("... has to be a float, defaulting to %f.", default)`
                log::warn!(
                    target: LOGGER_NAME,
                    "ODOO_BUS_RESERVE_CURSORS_RATIO has to be a float, defaulting to {:.6}.",
                    default,
                );
                default
            }
        },
        Err(_) => default,
    }
}

/// `odoo.evented` — set by the gevent preload in Python; the port maps it
/// onto the `gevent_enable` config flag (the closest equivalent, see the
/// status file).
fn odoo_evented() -> bool {
    config().gevent_enable
}

/// `random.uniform(0, span)`: the `rand` crate is not a dependency of this
/// crate, so the draw comes from the wall clock (nanos modulo the span)
/// instead of a uniform PRNG — see the status file.
fn retry_jitter(span: f64) -> f64 {
    let span_nanos = (span * 1_000_000_000.0) as u128;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as u128
        % span_nanos.max(1);
    nanos as f64 / 1_000_000_000.0
}

/// `stop_event.wait(delay)` inside the async loops: an async sleep. tokio
/// is a dev-only dependency of this crate, so the timer is an integration
/// seam — the server runtime provides it.
async fn stop_wait(seconds: f64) {
    let _ = seconds;
    todo!("TODO(port): bus_dispatcher.py:312 stop_event.wait(delay) in the async loops needs an async timer (tokio is a dev-only dependency of this crate)")
}

// ---------------------------------------------------------------------------
// Websockets
// ---------------------------------------------------------------------------

/// What the dispatcher needs from a `bus/websocket.py` `Websocket` (unit
/// bus-tls-websocket): the attributes it reads and the methods it calls.
/// The websocket unit implements this trait for its `Websocket` and hands
/// the dispatcher `Arc<dyn BusWebsocket>` handles (subscribe/unsubscribe).
pub trait BusWebsocket: Send + Sync {
    /// `websocket._db` — the database of the websocket.
    fn db(&self) -> &str;
    /// `websocket._session` (a clone; the dispatcher only reads it and
    /// replaces it wholesale with [`BusWebsocket::set_session`]).
    fn session(&self) -> Session;
    /// `websocket._session = session`.
    fn set_session(&self, session: Session);
    /// `websocket.state`.
    fn state(&self) -> ConnectionState;
    /// `websocket.close(code)`.
    fn close(&self, code: CloseCode);
    /// `websocket.send(payload, opcode)`.
    fn send(&self, payload: &[u8], opcode: Opcode) -> OdooResult<()>;
}

/// The identity of a websocket in the dispatcher's maps (Python uses the
/// `Websocket` objects themselves as dict keys; the port keys by the
/// pointer of the handle).
#[derive(Clone)]
pub struct WebsocketKey(Arc<dyn BusWebsocket>);

impl WebsocketKey {
    /// The key of a websocket handle.
    pub fn of(websocket: Arc<dyn BusWebsocket>) -> WebsocketKey {
        WebsocketKey(websocket)
    }

    /// The websocket handle (`self` in Python).
    pub fn websocket(&self) -> &Arc<dyn BusWebsocket> {
        &self.0
    }
}

impl PartialEq for WebsocketKey {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for WebsocketKey {}

impl std::hash::Hash for WebsocketKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (Arc::as_ptr(&self.0) as *const () as usize).hash(state);
    }
}

impl std::fmt::Debug for WebsocketKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WebsocketKey({:p})", Arc::as_ptr(&self.0))
    }
}

// ---------------------------------------------------------------------------
// Topics
// ---------------------------------------------------------------------------

/// Where a `ChannelTopic` sits in the dispatch flow (`DispatchState`,
/// bus_dispatcher.py:102).
///
/// - `IDLE`: Nothing to dispatch, not queued anywhere.
/// - `QUEUED`: In `_pending_topics_by_db`, awaiting a worker.
/// - `IN_FLIGHT`: Currently being processed by a worker.
/// - `DIRTY`: Still in flight, but a NOTIFY occurred since the claim.
///   Requeue once the worker is done.
#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchState {
    IDLE,
    QUEUED,
    IN_FLIGHT,
    DIRTY,
}

impl DispatchState {
    /// `DispatchState.value` (the Python enum values are the same names).
    pub fn as_str(self) -> &'static str {
        match self {
            DispatchState::IDLE => "IDLE",
            DispatchState::QUEUED => "QUEUED",
            DispatchState::IN_FLIGHT => "IN_FLIGHT",
            DispatchState::DIRTY => "DIRTY",
        }
    }
}

/// The mutable state of one channel topic (the attributes of the Python
/// `ChannelTopic` instance).
pub struct ChannelTopicState {
    channel: Value,
    dbname: String,
    state: DispatchState,
    /// Id of the last notification that is no longer in `history`. Used as
    /// a lower bound when fetching notifications.
    last_fetched_id: i64,
    /// History of last sent notifications in the format (notif_id,
    /// send_time) always sorted by notif_id ASC.
    history: Vec<(i64, Instant)>,
    /// When subscribing, put websockets in a waiting room until catch-up.
    /// Otherwise, we could miss notifications (e.g. already `IN_FLIGHT`
    /// with a greater id).
    waiting_room: HashMap<WebsocketKey, i64>,
    /// Snapshot of the waiting room taken when the topic is claimed, for
    /// the worker that currently owns this topic.
    waiting_room_snapshot: HashMap<WebsocketKey, i64>,
    /// The full subscribers (the Python `_websockets` frozenset — the port
    /// reads it under the topic's mutex, which the Python achieved by
    /// freezing the set).
    websockets: HashMap<WebsocketKey, Arc<dyn BusWebsocket>>,
}

/// The subscriber list and dispatch state of one channel (`ChannelTopic`,
/// bus_dispatcher.py:118): who is fully subscribed, who is still waiting
/// for their initial catch-up, how far notifications have been fetched so
/// far. One instance exists per channel that has at least one subscriber.
///
/// The Python mutates the topic's attributes under its database lock; the
/// port keeps them behind a per-topic mutex ([`ChannelTopic::lock`],
/// short sections, never across an await).
///
/// The Python uses the `ChannelTopic` objects themselves as set elements
/// (`_pending_topics_by_db` is a `set` of topics); the port compares them
/// by identity (the pointer of the shared state).
#[derive(Clone)]
pub struct ChannelTopic(Arc<Mutex<ChannelTopicState>>);

impl PartialEq for ChannelTopic {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ChannelTopic {}

impl std::hash::Hash for ChannelTopic {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (Arc::as_ptr(&self.0) as *const () as usize).hash(state);
    }
}

impl std::fmt::Debug for ChannelTopic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.lock();
        f.debug_struct("ChannelTopic")
            .field("channel", &state.channel)
            .field("state", &state.state.as_str())
            .finish()
    }
}

impl ChannelTopic {
    /// `ChannelTopic(channel, last_fetched_id)` (bus_dispatcher.py:150).
    pub fn new(channel: Value, last_fetched_id: i64) -> ChannelTopic {
        // `self._dbname = channel[0]`
        let dbname = channel
            .idx(0)
            .unwrap_or_else(|| panic!("ChannelTopic: the channel {channel} has no database name"))
            .to_string();
        ChannelTopic(Arc::new(Mutex::new(ChannelTopicState {
            channel,
            dbname,
            state: DispatchState::IDLE,
            last_fetched_id,
            history: Vec::new(),
            waiting_room: HashMap::new(),
            waiting_room_snapshot: HashMap::new(),
            websockets: HashMap::new(),
        })))
    }

    /// The topic's state mutex (the Python topic attributes under the
    /// database lock).
    pub fn lock(&self) -> MutexGuard<'_, ChannelTopicState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `topic._channel`.
    pub fn channel(&self) -> Value {
        self.lock().channel.clone()
    }

    /// The channel as a map key.
    pub fn channel_key(&self) -> ChannelKey {
        ChannelKey::of(&self.lock().channel)
    }

    /// `topic._dbname`.
    pub fn dbname(&self) -> String {
        self.lock().dbname.clone()
    }

    /// `topic._state`.
    pub fn state(&self) -> DispatchState {
        self.lock().state
    }

    /// `topic._state = state`.
    pub fn set_state(&self, state: DispatchState) {
        self.lock().state = state;
    }

    /// How much time (in second) the history of last dispatched
    /// notifications is kept in memory for each topic
    /// (`MAX_HISTORY_SEC`, bus_dispatcher.py:148).
    ///
    /// To avoid duplicate notifications, we fetch them based on their ids.
    /// However during parallel transactions, ids are assigned immediately
    /// (at `INSERT` time), but the notifications are dispatched at `COMMIT`
    /// time. This means lower id notifications might be dispatched after
    /// higher id notifications. Simply incrementing the last id is
    /// sufficient to guarantee no duplicates, but it is not sufficient to
    /// guarantee all notifications are dispatched, and in particular not
    /// sufficient for those with a lower id coming after a higher id was
    /// dispatched. To solve the issue of missed notifications, the lowest
    /// id is held back by a few seconds to give time for concurrent
    /// transactions to finish. To avoid dispatching duplicate notifications,
    /// the history of already dispatched notifications during this period is
    /// kept in memory in `_history` and the corresponding notifications are
    /// discarded from subsequent dispatching.
    pub const MAX_HISTORY_SEC: f64 = 10.0;

    /// `topic.excluded_ids` (bus_dispatcher.py:171): Notification IDs
    /// within the safety window and that should therefore be excluded to
    /// avoid duplicates.
    pub fn excluded_ids(&self) -> HashSet<i64> {
        self.lock().history.iter().map(|(notif_id, _)| *notif_id).collect()
    }

    /// `topic._update_history(notifications)` (bus_dispatcher.py:176):
    /// update the safety window after dispatching notifications. See
    /// [`ChannelTopic::MAX_HISTORY_SEC`].
    ///
    /// Discard all the smallest notification ids that have expired and
    /// increment `last_fetched_id` accordingly. History can only be trimmed
    /// of ids that are below the new `last_fetched_id` otherwise some
    /// notifications might be dispatched again.
    ///
    /// For example, if the threshold is 10s, and the state is: last id 2,
    /// history [(3, 8s), (6, 10s), (7, 7s)] If 6 is removed because it is
    /// above the threshold, the next query will be (id > 2 AND id NOT IN
    /// (3, 7)) which will fetch 6 again. 6 can only be removed after 3
    /// reaches the threshold and is removed as well, and if 4 appears in
    /// the meantime, 3 can be removed but 6 will have to wait for 4 to
    /// reach the threshold as well.
    pub fn _update_history(&self, notifications: &[&Object]) {
        let mut state = self.lock();
        let now = Instant::now();
        // `insort(self._history, (notif["id"], now))` — the ids are unique,
        // sorting by id is the tuple order.
        for notification in notifications {
            let notif_id = notification_id(notification);
            let position = state.history.partition_point(|(id, _)| *id < notif_id);
            state.history.insert(position, (notif_id, now));
        }
        let mut last_index: Option<usize> = None;
        for (index, (_, ts)) in state.history.iter().enumerate() {
            if now.duration_since(*ts).as_secs_f64() > Self::MAX_HISTORY_SEC {
                last_index = Some(index);
            } else {
                break;
            }
        }
        if let Some(last_index) = last_index {
            state.last_fetched_id = state
                .last_fetched_id
                .max(state.history[last_index].0);
            state.history.drain(..=last_index);
        }
    }

    /// `ChannelTopic._forward_notifications(notifications, websockets)`
    /// (bus_dispatcher.py:204): serialize `notifications` once and send
    /// them to every websocket in `websockets`.
    pub fn _forward_notifications(
        notifications: &[&Object],
        websockets: impl IntoIterator<Item = Arc<dyn BusWebsocket>>,
    ) -> OdooResult<()> {
        if notifications.is_empty() {
            return Ok(());
        }
        let payload = orjson::dumps(&Value::Array(
            notifications.iter().map(|notification| Value::Object((*notification).clone())).collect(),
        ))?;
        for websocket in websockets {
            match websocket.send(&payload, Opcode::TEXT) {
                Ok(()) => {}
                // Closed in the meantime: the state was changed to
                // `CLOSING/CLOSED`.
                Err(err) if is_invalid_state(&err) => {}
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }

    /// `topic.dispatch_notifications(notifications)` (bus_dispatcher.py:217):
    /// dispatch notifications to subscribers and update the notification
    /// history.
    ///
    /// :param notifications: this channel's notifications, sorted by id,
    ///     covering both the regular and the waiting room's range.
    pub fn dispatch_notifications(&self, notifications: &[Object]) -> OdooResult<()> {
        if notifications.is_empty() {
            return Ok(());
        }
        // Websockets in the waiting room can have different starting
        // points: catch each of them up from its own last id.
        {
            let state = self.lock();
            for (websocket_key, last_id) in state.waiting_room_snapshot.iter() {
                let catchup_from_idx = notifications
                    .partition_point(|notification| notification_id(notification) <= *last_id);
                if catchup_from_idx == notifications.len() {
                    continue; // Already up to date, nothing to catch up.
                }
                let catchup: Vec<&Object> = notifications[catchup_from_idx..].iter().collect();
                Self::_forward_notifications(&catchup, [websocket_key.websocket().clone()])?;
            }
        }
        let (new_from_idx, excluded_ids, websockets) = {
            let state = self.lock();
            (
                notifications
                    .partition_point(|notification| notification_id(notification) <= state.last_fetched_id),
                state.history.iter().map(|(notif_id, _)| *notif_id).collect::<HashSet<i64>>(),
                state.websockets.values().cloned().collect::<Vec<_>>(),
            )
        };
        let mut new_notifications: Vec<&Object> = notifications[new_from_idx..].iter().collect();
        // `if excluded_ids := self.excluded_ids:`
        if !excluded_ids.is_empty() {
            new_notifications
                .retain(|notification| !excluded_ids.contains(&notification_id(notification)));
        }
        if !new_notifications.is_empty() {
            Self::_forward_notifications(&new_notifications, websockets)?;
            self._update_history(&new_notifications);
        }
        Ok(())
    }

    /// Remove a websocket from the waiting room snapshot
    /// (`topic._waiting_room_snapshot.pop(websocket, None)` of
    /// `_kick_invalid_sessions`).
    pub fn remove_waiting_room_snapshot(&self, websocket_key: &WebsocketKey) {
        self.lock().waiting_room_snapshot.remove(websocket_key);
    }
}

/// `notification["id"]` — a bus notification is
/// `{"id": <int>, "message": ...}`.
fn notification_id(notification: &Object) -> i64 {
    notification.get("id").and_then(Value::to_i64).unwrap_or_else(|| {
        panic!("a bus notification should be {{'id': int, 'message': ...}}")
    })
}

// ---------------------------------------------------------------------------
// Stop event, pending queue
// ---------------------------------------------------------------------------

/// `threading.Event` (`stop_event`, bus_dispatcher.py:582): a flag with a
/// timed wait, set when the server shuts down.
pub struct StopEvent {
    set: Mutex<bool>,
    cond: Condvar,
}

impl StopEvent {
    fn new() -> StopEvent {
        StopEvent { set: Mutex::new(false), cond: Condvar::new() }
    }

    /// `stop_event.set()`.
    pub fn set(&self) {
        *self.set.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.cond.notify_all();
    }

    /// `stop_event.is_set()`.
    pub fn is_set(&self) -> bool {
        *self.set.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `stop_event.wait(timeout)`: block the calling thread up to
    /// `timeout`, return whether the event is set.
    pub fn wait(&self, timeout: Duration) -> bool {
        let guard = self.set.lock().unwrap_or_else(|e| e.into_inner());
        let (guard, _) = self
            .cond
            .wait_timeout_while(guard, timeout, |set| !*set)
            .unwrap_or_else(|e| e.into_inner());
        *guard
    }
}

/// `stop_event = threading.Event()` (bus_dispatcher.py:582) — the
/// process-wide stop event. The Python wires it with
/// `CommonServer.on_stop(stop_event.set)`; the server unit calls
/// [`stop_event`]'s `set` on shutdown.
pub fn stop_event() -> &'static StopEvent {
    static STOP_EVENT: LazyLock<StopEvent> = LazyLock::new(StopEvent::new);
    &STOP_EVENT
}

/// `queue.Queue` of database names waiting for dispatch
/// (`_pending_dbname_queue`, bus_dispatcher.py:264): a `Mutex<VecDeque>` +
/// `Condvar` pair with the blocking `get(timeout)` of the Python queue.
struct PendingQueue {
    items: Mutex<VecDeque<String>>,
    available: Condvar,
}

impl PendingQueue {
    fn new() -> PendingQueue {
        PendingQueue { items: Mutex::new(VecDeque::new()), available: Condvar::new() }
    }

    /// `queue.put(dbname)`.
    fn put(&self, dbname: String) {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(dbname);
        self.available.notify_one();
    }

    /// `queue.get(timeout)`: `None` on timeout (`queue.Empty`).
    fn get_timeout(&self, timeout: Duration) -> Option<String> {
        let guard = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let (mut guard, _) = self
            .available
            .wait_timeout_while(guard, timeout, |items| items.is_empty())
            .unwrap_or_else(|e| e.into_inner());
        guard.pop_front()
    }

    /// `queue.qsize()` (test helper).
    #[cfg(test)]
    fn len(&self) -> usize {
        self.items.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

// ---------------------------------------------------------------------------
// The dispatcher
// ---------------------------------------------------------------------------

/// The dispatcher maps (`_pending_topics_by_db`, `_topic_by_channel`,
/// `_topics_by_websocket`, `_lock_by_dbname`).
#[derive(Default)]
struct DispatcherState {
    /// Topics awaiting dispatch. Used to quickly find pending topics when a
    /// worker acquire a DB in order to batch topics from the same DB
    /// together.
    pending_topics_by_db: HashMap<String, HashSet<ChannelTopic>>,
    /// One topic per channel (keyed by the channel key — the Python dict
    /// keys with the channel tuples).
    topic_by_channel: HashMap<ChannelKey, ChannelTopic>,
    /// The topics a websocket is subscribed to.
    topics_by_websocket: HashMap<WebsocketKey, HashSet<ChannelTopic>>,
}

/// The bus notification dispatcher (`BusDispatcher`, bus_dispatcher.py:253)
/// — a `threading.Thread` subclass in Python; the port keeps the object
/// with the same methods and the server runtime runs [`BusDispatcher::run`]
/// and [`BusDispatcher::_worker_run`] loops.
pub struct BusDispatcher {
    /// Queue of database names waiting for dispatch.
    pending_dbname_queue: PendingQueue,
    /// Guards every mutation of the dispatcher maps and topics (the
    /// Python per-database locks — one dispatcher-wide lock in the port,
    /// see the status file).
    state: Mutex<DispatcherState>,
    /// Guards the startup (`_start_lock`).
    start_lock: Mutex<()>,
    /// The started bookkeeping (`is_alive` — the port does not spawn its
    /// own threads).
    started: AtomicBool,
}

impl BusDispatcher {
    /// `BusDispatcher()` (bus_dispatcher.py:260).
    pub fn new() -> BusDispatcher {
        BusDispatcher {
            pending_dbname_queue: PendingQueue::new(),
            state: Mutex::new(DispatcherState::default()),
            start_lock: Mutex::new(()),
            started: AtomicBool::new(false),
        }
    }

    /// `dispatch = BusDispatcher()` (bus_dispatcher.py:581) — the
    /// process-wide dispatcher, initialized on first use.
    pub fn dispatch() -> &'static BusDispatcher {
        static DISPATCH: LazyLock<BusDispatcher> = LazyLock::new(BusDispatcher::new);
        &DISPATCH
    }

    /// `is_alive()` — the port does not run its own threads; the flag is
    /// the started bookkeeping of [`BusDispatcher::_ensure_started`].
    pub fn is_alive(&self) -> bool {
        self.started.load(Ordering::SeqCst)
    }

    /// The dispatcher state mutex (the Python database locks).
    fn state_lock(&self) -> MutexGuard<'_, DispatcherState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ------------------------------------------------------
    // LISTENER / WORKER ORCHESTRATION
    // ------------------------------------------------------

    /// Ensure the `BusDispatcher` listener loop as well as the dispatcher
    /// workers are started (`_ensure_started`, bus_dispatcher.py:279).
    pub fn _ensure_started(&self) {
        // `with contextlib.suppress(RuntimeError)` — a double start raises
        // in Python; guarded here by `is_alive` and the start lock.
        if self.is_alive() {
            return;
        }
        let _start_lock = self.start_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_alive() {
            return;
        }
        // `self.start()` runs `run()` — the listener loop — and the loop
        // below starts the workers. The port has no task spawner in this
        // crate: the server unit starts `run()` and the `pool_size`
        // `_worker_run()` loops on its runtime (see the status file).
        let pool_size = if !odoo_evented() {
            THREADED_POOL_SIZE
        } else {
            // `config["db_maxconn_gevent"] or config["db_maxconn"]`
            let available_cursors = config()
                .db_maxconn_gevent
                .filter(|&count| count != 0)
                .unwrap_or(config().db_maxconn) as f64;
            let reserved = (available_cursors * *RESERVE_CURSORS_RATIO).ceil();
            // -1 for the listener's persistent cursor on `db_system`.
            (available_cursors - reserved - 1.0).max(1.0) as i64
        };
        // `_logger.info("Bus: starting %d dispatch workers", pool_size)`
        log::info!(target: LOGGER_NAME, "Bus: starting {pool_size} dispatch workers");
        self.started.store(true, Ordering::SeqCst);
        todo!(
            "TODO(port): bus_dispatcher.py:288 spawning the listener thread (`self.start()` → `run()`) and the {pool_size} `_worker_run` workers needs a task spawner; the server unit starts them on its runtime"
        );
    }

    /// `while not stop_event.is_set(): try: fn() except Exception: ...;
    /// stop_event.wait(...)` (`_run_with_retry`, bus_dispatcher.py:304).
    async fn _run_with_retry<F, Fut>(&self, f: F, label: &str)
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = OdooResult<()>>,
    {
        while !stop_event().is_set() {
            match f().await {
                Ok(()) => {}
                Err(exc) => {
                    // `isinstance(exc, (InterfaceError, PoolError))`
                    let connection_error =
                        matches!(&exc, OdooError::Sql(sql) if sql.is_connection_error());
                    if connection_error && stop_event().is_set() {
                        continue;
                    }
                    // `_logger.exception("%s error, sleep and retry.", label)`
                    log::error!(target: LOGGER_NAME, "{label} error, sleep and retry.\n{exc:?}");
                }
            }
            // `stop_event.wait(ERROR_RETRY_DELAY + random.uniform(0, ERROR_RETRY_JITTER))`
            stop_wait(ERROR_RETRY_DELAY + retry_jitter(ERROR_RETRY_JITTER)).await;
        }
    }

    /// The NOTIFY payload handling of `_listener_loop`
    /// (bus_dispatcher.py:331-354): parse the payload (a json list of
    /// channels) and queue the idle topics / flag the in-flight ones dirty.
    ///
    /// The Python try wraps the whole parsing loop: one malformed channel
    /// drops the remaining ones with a single warning.
    pub fn queue_notified_channels(&self, payload: &[u8]) {
        let channels = match Self::_parse_notify_payload(payload) {
            Ok(channels) => channels,
            Err(_) => {
                // `_logger.warning("Bus._listener_loop ignored malformed imbus
                // payload: %r", payload)`
                log::warn!(
                    target: LOGGER_NAME,
                    "Bus._listener_loop ignored malformed imbus payload: {}",
                    Value::binary(payload.to_vec()).py_repr(),
                );
                return;
            }
        };
        // `channels_by_dbname = defaultdict(list)` — insertion ordered.
        let mut channels_by_dbname: Vec<(String, Vec<Value>)> = Vec::new();
        let mut group_index: HashMap<String, usize> = HashMap::new();
        for channel in channels {
            let dbname = channel.idx(0).unwrap_or(&Value::Null).to_string();
            match group_index.get(&dbname) {
                Some(&index) => channels_by_dbname[index].1.push(channel),
                None => {
                    group_index.insert(dbname.clone(), channels_by_dbname.len());
                    channels_by_dbname.push((dbname, vec![channel]));
                }
            }
        }
        for (_dbname, channels) in channels_by_dbname {
            let mut state = self.state_lock();
            for channel in channels {
                let Some(topic) =
                    state.topic_by_channel.get(&ChannelKey::of(&channel)).cloned()
                else {
                    continue;
                };
                match topic.state() {
                    DispatchState::IDLE => self._queue_topic(&mut state, &topic),
                    DispatchState::IN_FLIGHT => {
                        // Do not enqueue directly, otherwise two workers could
                        // race to fetch the same topic and order/unicity
                        // wouldn't be guaranteed.
                        topic.set_state(DispatchState::DIRTY);
                    }
                    // DIRTY and QUEUED: stay in that state.
                    _ => {}
                }
            }
        }
    }

    /// The payload parsing of `_listener_loop` (bus_dispatcher.py:335-339):
    /// `orjson.loads(payload)`, then for each channel `tuplify(channel)`,
    /// `hash(channel)` (used as a key of `_topic_by_channel`) and
    /// `channel[0]` (grouped by dbname). Anything malformed — bad json, an
    /// unhashable channel, a channel without a database name, a
    /// non-iterable payload — is the Python `ValueError`/`LookupError`/
    /// `TypeError` arm.
    fn _parse_notify_payload(payload: &[u8]) -> Result<Vec<Value>, ()> {
        let channels = orjson::loads(payload).map_err(|_| ())?;
        let mut result = Vec::new();
        for channel in channels.as_slice().ok_or(())? {
            let channel = tuplify(channel.clone());
            // `hash(channel)` — the scalars and tuples of hashables are
            // hashable, dicts are not.
            if !is_hashable(&channel) {
                return Err(());
            }
            // `channel[0]`
            if channel.idx(0).is_none() {
                return Err(());
            }
            result.push(channel);
        }
        Ok(result)
    }

    /// Listen for NOTIFY imbus and queue the channels for a worker to
    /// dispatch notifications to the topic's subscribers
    /// (`_listener_loop`, bus_dispatcher.py:314).
    async fn _listener_loop(&self) -> OdooResult<()> {
        let db_system = config().db_system.clone().unwrap_or_default();
        // `_logger.info("Bus._listener_loop listen imbus on db %s", db_system)`
        log::info!(target: LOGGER_NAME, "Bus._listener_loop listen imbus on db {db_system}");
        // `odoo.sql_db.db_connect(db_system).cursor()`, `cr.execute("listen
        // imbus")`, `cr.commit()`, then `conn.poll()`/`conn.notifies` on a
        // `selectors.DefaultSelector`: psycopg2's asynchronous notification
        // API has no equivalent in this crate's dependencies (sqlx's
        // `PgListener` would be the port). Each NOTIFY payload is handled
        // by [`BusDispatcher::queue_notified_channels`].
        todo!("TODO(port): bus_dispatcher.py:314 LISTEN imbus needs a PostgreSQL notification client (sqlx PgListener is not in this crate's dependencies)")
    }

    /// The thread body of the listener (`run`, bus_dispatcher.py:356) —
    /// the server runtime starts it.
    pub async fn run(&self) {
        self._run_with_retry(|| self._listener_loop(), "Bus._listener_loop").await;
    }

    /// The worker body (`_worker_loop`, bus_dispatcher.py:359).
    async fn _worker_loop(&self) -> OdooResult<()> {
        while !stop_event().is_set() {
            // `queue.Queue.get(timeout=POLL_TIMEOUT)` — `queue.Empty` → continue.
            let Some(dbname) = self
                .pending_dbname_queue
                .get_timeout(Duration::from_secs_f64(POLL_TIMEOUT))
            else {
                continue;
            };
            let topics = self._claim(&dbname);
            if topics.is_empty() {
                // Every channel for this db was unsubscribed by the time this
                // worker picked it up.
                continue;
            }
            // `with acquire_cursor(dbname) as cr:` — an exhausted pool raises
            // the `PoolError` of `acquire_cursor` to `_run_with_retry`, like
            // the Python.
            let result = acquire_cursor(&dbname, |cr| {
                let topics = topics.clone();
                async move {
                    self._kick_invalid_sessions(&cr, &topics).await?;
                    // Dispatch each batch before the next fetch to avoid
                    // pulling all the notifications into memory.
                    let mut batches = self._fetch(&cr, &topics);
                    while let Some(NotificationBatch { notifications_by_channel, .. }) =
                        batches.next().await?
                    {
                        self._dispatch(&topics, &notifications_by_channel)?;
                    }
                    Ok(())
                }
            })
            .await;
            let mut success = false;
            match &result {
                Ok(()) => success = true,
                // `except psycopg2.Error` — a temporary database failure:
                // retry quickly instead of falling back to the long retry
                // delay used for unexpected errors.
                Err(exc) if matches!(exc, OdooError::Sql(_)) => {
                    if !stop_event().is_set() {
                        // `_logger.exception("Bus._worker_loop: failed to fetch
                        // notifications for db %s.", dbname)`
                        log::error!(
                            target: LOGGER_NAME,
                            "Bus._worker_loop: failed to fetch notifications for db {dbname}.\n{exc:?}",
                        );
                        stop_wait(BATCH_RETRY_DELAY).await;
                    }
                }
                Err(_) => {}
            }
            // `finally: self._release_claims(dbname, topics, rollback=not success)`
            self._release_claims(&dbname, &topics, !success);
            result?;
        }
        Ok(())
    }

    /// The thread body of the workers (`_worker_run`,
    /// bus_dispatcher.py:391) — the server runtime starts `pool_size` of
    /// them.
    pub async fn _worker_run(&self) {
        self._run_with_retry(|| self._worker_loop(), "Bus._worker_run").await;
    }

    // ------------------------------------------------------
    // TOPIC / WORKER LOGIC
    // ------------------------------------------------------

    /// Subscribe the websocket to `channels`, replacing any existing
    /// subscription (`subscribe`, bus_dispatcher.py:398).
    ///
    /// `last_fetched_id` only sets the starting point for channels the
    /// websocket isn't subscribed to yet.
    pub fn subscribe(&self, channels: &[Value], last_fetched_id: i64, websocket: Arc<dyn BusWebsocket>) {
        if channels.is_empty() {
            self.unsubscribe(&websocket);
            return;
        }
        let websocket_key = WebsocketKey::of(websocket);
        let mut state = self.state_lock();
        // `current_topics = self._topics_by_websocket.get(websocket, set())`
        let current_topics =
            state.topics_by_websocket.get(&websocket_key).cloned().unwrap_or_default();
        let mut next_topics: HashSet<ChannelTopic> = HashSet::new();
        for channel in channels {
            // Python iterates the `set(channels)`
            let channel = tuplify(channel.clone());
            let key = ChannelKey::of(&channel);
            let topic = match state.topic_by_channel.get(&key) {
                Some(topic) => topic.clone(),
                None => {
                    let topic = ChannelTopic::new(channel, last_fetched_id);
                    state.topic_by_channel.insert(key, topic.clone());
                    topic
                }
            };
            next_topics.insert(topic.clone());
            let already_known = {
                let topic_state = topic.lock();
                topic_state.websockets.contains_key(&websocket_key)
                    || topic_state.waiting_room.contains_key(&websocket_key)
                    || topic_state.waiting_room_snapshot.contains_key(&websocket_key)
            };
            if already_known {
                continue;
            }
            // Not yet a full subscriber nor in the waiting room: put in the
            // waiting room for catch-up.
            let current_state = {
                let mut topic_state = topic.lock();
                topic_state.waiting_room.insert(websocket_key.clone(), last_fetched_id);
                let current_state = topic_state.state;
                if current_state == DispatchState::IN_FLIGHT {
                    topic_state.state = DispatchState::DIRTY;
                }
                current_state
            };
            if current_state == DispatchState::IDLE {
                self._queue_topic(&mut state, &topic);
            }
        }
        for topic in &current_topics {
            if next_topics.contains(topic) {
                continue;
            }
            {
                let mut topic_state = topic.lock();
                topic_state.websockets.remove(&websocket_key);
                topic_state.waiting_room.remove(&websocket_key);
            }
            self._drop_topic_if_empty(&mut state, topic);
        }
        state.topics_by_websocket.insert(websocket_key, next_topics);
        drop(state);
        self._ensure_started();
    }

    /// `unsubscribe(websocket)` (bus_dispatcher.py:438).
    pub fn unsubscribe(&self, websocket: &Arc<dyn BusWebsocket>) {
        let websocket_key = WebsocketKey::of(websocket.clone());
        let mut state = self.state_lock();
        // `for topic in self._topics_by_websocket.pop(websocket, set()):`
        if let Some(topics) = state.topics_by_websocket.remove(&websocket_key) {
            for topic in topics {
                {
                    let mut topic_state = topic.lock();
                    topic_state.websockets.remove(&websocket_key);
                    topic_state.waiting_room.remove(&websocket_key);
                }
                self._drop_topic_if_empty(&mut state, &topic);
            }
        }
    }

    /// `_queue_topic(topic)` (bus_dispatcher.py:453).
    ///
    /// Must be called with the dispatcher state locked (the Python dbname
    /// lock).
    fn _queue_topic(&self, state: &mut DispatcherState, topic: &ChannelTopic) {
        topic.set_state(DispatchState::QUEUED);
        let topics = state.pending_topics_by_db.entry(topic.dbname()).or_default();
        let is_empty = topics.is_empty();
        topics.insert(topic.clone());
        if is_empty {
            self.pending_dbname_queue.put(topic.dbname());
        }
    }

    /// `_drop_topic_if_empty(topic)` (bus_dispatcher.py:462).
    ///
    /// Must be called with the dispatcher state locked (the Python dbname
    /// lock).
    fn _drop_topic_if_empty(&self, state: &mut DispatcherState, topic: &ChannelTopic) -> bool {
        {
            let topic_state = topic.lock();
            if !topic_state.websockets.is_empty()
                || !topic_state.waiting_room.is_empty()
                // There might still be waiting sockets in an ongoing claim.
                // Let the worker drop the topic if necessary when releasing.
                || matches!(topic_state.state, DispatchState::IN_FLIGHT | DispatchState::DIRTY)
            {
                return false;
            }
        }
        let dbname = topic.dbname();
        state.topic_by_channel.remove(&topic.channel_key());
        if let Some(topics) = state.pending_topics_by_db.get_mut(&dbname) {
            topics.remove(topic);
            if topics.is_empty() {
                state.pending_topics_by_db.remove(&dbname);
            }
        }
        true
    }

    /// Claim the pending topics for `dbname`: mark them `IN_FLIGHT` and
    /// snapshot their waiting room. Returns the claimed topics
    /// (`_claim`, bus_dispatcher.py:479).
    pub fn _claim(&self, dbname: &str) -> Vec<ChannelTopic> {
        let mut state = self.state_lock();
        let Some(topics) = state.pending_topics_by_db.remove(dbname) else {
            return Vec::new();
        };
        for topic in &topics {
            // Claim the topic: mark it IN_FLIGHT and swap its waiting room
            // into a snapshot so websockets subscribing while this batch runs
            // are excluded.
            let mut topic_state = topic.lock();
            topic_state.state = DispatchState::IN_FLIGHT;
            topic_state.waiting_room_snapshot = std::mem::take(&mut topic_state.waiting_room);
        }
        topics.into_iter().collect()
    }

    /// Release topics back to the dispatcher and resolve their waiting room
    /// (`_release_claims`, bus_dispatcher.py:493).
    ///
    /// If `rollback` is false, waiting websockets are promoted to full
    /// subscribers and topics are re-queued only if `DIRTY`.
    ///
    /// If `rollback` is true, the waiting room snapshot is restored to its
    /// pre-claim state and topics are re-queued for a retry.
    pub fn _release_claims(&self, dbname: &str, topics: &[ChannelTopic], rollback: bool) {
        // The database of the claimed topics (the Python uses it for the
        // per-database lock; the port locks the whole dispatcher).
        let _ = dbname;
        let mut state = self.state_lock();
        for topic in topics {
            let is_dirty = topic.state() == DispatchState::DIRTY;
            topic.set_state(DispatchState::IDLE);
            // Skip websockets that left during claim to avoid restoring dead
            // subscriptions (`topic in self._topics_by_websocket.get(websocket, ())`).
            let retained: Vec<(WebsocketKey, i64)> = {
                let topic_state = topic.lock();
                topic_state
                    .waiting_room_snapshot
                    .iter()
                    .filter(|(websocket_key, _)| {
                        state
                            .topics_by_websocket
                            .get(websocket_key)
                            .is_some_and(|topics| topics.contains(topic))
                    })
                    .map(|(websocket_key, last_id)| (websocket_key.clone(), *last_id))
                    .collect()
            };
            {
                let mut topic_state = topic.lock();
                if rollback {
                    for (websocket_key, last_id) in retained {
                        topic_state.waiting_room.insert(websocket_key, last_id);
                    }
                } else {
                    for (websocket_key, _) in retained {
                        // `topic._websockets.union(ws for ws, _ in retained_snapshot)`
                        topic_state
                            .websockets
                            .insert(websocket_key.clone(), websocket_key.websocket().clone());
                    }
                }
                topic_state.waiting_room_snapshot.clear();
            }
            if self._drop_topic_if_empty(&mut state, topic) {
                continue;
            }
            if is_dirty || rollback {
                self._queue_topic(&mut state, topic);
            }
        }
    }

    /// Fetch pending notifications for the given topics, one batch at a
    /// time (`_fetch`, bus_dispatcher.py:529). See
    /// `fetch_bus_notification_batches`.
    pub fn _fetch<'a>(&self, cr: &'a Cursor, topics: &[ChannelTopic]) -> NotificationBatches<'a> {
        let (channels_by_last_fetched_id, ignore_ids) = self._fetch_parameters(topics);
        fetch_bus_notification_batches(cr, &channels_by_last_fetched_id, &ignore_ids)
    }

    /// The `_fetch` prelude (bus_dispatcher.py:532-543), extracted so it
    /// can be tested without a database: the channels grouped by their
    /// fetch origin and the ids excluded from the fetch.
    fn _fetch_parameters(&self, topics: &[ChannelTopic]) -> (Vec<(i64, Vec<Value>)>, Vec<Value>) {
        // `channels_by_last_fetched_id = defaultdict(list)`
        let mut channels_by_last_fetched_id: Vec<(i64, Vec<Value>)> = Vec::new();
        let mut group_index: HashMap<i64, usize> = HashMap::new();
        let mut excluded_ids: HashSet<i64> = HashSet::new();
        for topic in topics {
            let (channel, last_fetched_id, topic_excluded) = {
                let topic_state = topic.lock();
                let (last_fetched_id, from_waiting_room) =
                    if !topic_state.waiting_room_snapshot.is_empty() {
                        // `min(topic._last_fetched_id, min(topic._waiting_room_snapshot.values()))`
                        let waiting_min = topic_state
                            .waiting_room_snapshot
                            .values()
                            .copied()
                            .min()
                            .unwrap_or(i64::MAX);
                        (topic_state.last_fetched_id.min(waiting_min), true)
                    } else {
                        (topic_state.last_fetched_id, false)
                    };
                // `excluded_ids.update(topic.excluded_ids)` — a topic with a
                // waiting room fetches from its lowest waiting id and
                // redelivers the already-dispatched range to its
                // subscribers, whose deduplication is the history.
                let topic_excluded = if from_waiting_room {
                    Vec::new()
                } else {
                    topic_state.history.iter().map(|(notif_id, _)| *notif_id).collect()
                };
                (topic_state.channel.clone(), last_fetched_id, topic_excluded)
            };
            excluded_ids.extend(topic_excluded);
            match group_index.get(&last_fetched_id) {
                Some(&index) => channels_by_last_fetched_id[index].1.push(channel),
                None => {
                    group_index.insert(last_fetched_id, channels_by_last_fetched_id.len());
                    channels_by_last_fetched_id.push((last_fetched_id, vec![channel]));
                }
            }
        }
        let ignore_ids: Vec<Value> = excluded_ids.into_iter().map(Value::from).collect();
        (channels_by_last_fetched_id, ignore_ids)
    }

    /// `_dispatch(topics, notifications_by_channel)` (bus_dispatcher.py:546).
    pub fn _dispatch(
        &self,
        topics: &[ChannelTopic],
        notifications_by_channel: &NotificationsByChannel,
    ) -> OdooResult<()> {
        if notifications_by_channel.is_empty() {
            return Ok(());
        }
        for topic in topics {
            let notifications = notifications_by_channel.get(&topic.channel()).cloned();
            topic.dispatch_notifications(notifications.as_deref().unwrap_or(&[]))?;
        }
        Ok(())
    }

    /// Validate every websocket's session and close those that fail
    /// (`_kick_invalid_sessions`, bus_dispatcher.py:556).
    pub async fn _kick_invalid_sessions(&self, cr: &Cursor, topics: &[ChannelTopic]) -> OdooResult<()> {
        // `session_by_websocket = {ws: ws._session for ...}` — dedupe by
        // websocket identity.
        let mut session_by_websocket: Vec<(WebsocketKey, Session)> = Vec::new();
        let mut seen: HashSet<WebsocketKey> = HashSet::new();
        for topic in topics {
            let topic_state = topic.lock();
            let websockets = topic_state
                .websockets
                .values()
                .cloned()
                .chain(
                    topic_state
                        .waiting_room_snapshot
                        .keys()
                        .map(|websocket_key| websocket_key.websocket().clone()),
                );
            for websocket in websockets {
                let websocket_key = WebsocketKey::of(websocket);
                if seen.insert(websocket_key.clone()) {
                    let session = websocket_key.websocket().session();
                    session_by_websocket.push((websocket_key, session));
                }
            }
        }
        let sessions: Vec<Session> =
            session_by_websocket.iter().map(|(_, session)| session.clone()).collect();
        let resolved_by_sid = check_sessions(cr, sessions).await?;
        let mut invalid: Vec<WebsocketKey> = Vec::new();
        for (websocket_key, session) in &session_by_websocket {
            // `if resolved := resolved_by_sid.get(session.sid):`
            if let Some(resolved) = resolved_by_sid.get(session.sid()) {
                websocket_key.websocket().set_session(resolved.clone());
            } else {
                invalid.push(websocket_key.clone());
            }
        }
        for websocket_key in &invalid {
            let websocket = websocket_key.websocket();
            if websocket.state() == ConnectionState::OPEN {
                websocket.close(CloseCode::SESSION_EXPIRED);
            }
            self.unsubscribe(websocket);
            for topic in topics {
                topic.remove_waiting_room_snapshot(websocket_key);
            }
        }
        Ok(())
    }
}

/// Python `hash(channel)` — the scalars and tuples of hashables are
/// hashable, dicts are not (dates, datetimes, timedeltas and bytes are).
fn is_hashable(value: &Value) -> bool {
    match value {
        Value::Object(_) => false,
        Value::Array(items) | Value::Tuple(items) => items.iter().all(is_hashable),
        _ => true,
    }
}

// The Python module tail:
//
// ```python
// # Partially undo a2ed3d3d5bdb6025a1ba14ad557a115a86413e65
// # BusDispatcher has a lazy start, so we could initialize it anyway
// # And this avoids the Bus unavailable error messages
// dispatch = BusDispatcher()
// stop_event = threading.Event()
// CommonServer.on_stop(stop_event.set)
// ```
//
// `dispatch` is [`BusDispatcher::dispatch`], `stop_event` is [`stop_event`];
// the `CommonServer.on_stop` hook is wired by the server unit (it calls
// `stop_event().set()` on shutdown).
