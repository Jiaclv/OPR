//! Tests of `bus_dispatcher.rs`: the notification/history bookkeeping and
//! the dispatch state machine (Python's `odoo/addons/bus/tests/
//! test_websocket_dispatching.py` needs a database and websockets — the
//! state machine itself is covered here with mock websockets).

use std::sync::Mutex;

use super::*;
use crate::websocket_protocol::invalid_state;

/// A websocket handle recording what the dispatcher sent to it. The tests
/// keep the concrete `Arc<MockWebsocket>` around for the assertions and
/// pass it to the dispatcher as `Arc<dyn BusWebsocket>` (an implicit
/// unsizing coercion).
struct MockWebsocket {
    db: &'static str,
    session: Mutex<Session>,
    state: Mutex<ConnectionState>,
    sent: Mutex<Vec<Vec<u8>>>,
    closed: Mutex<Vec<u16>>,
}

impl MockWebsocket {
    /// A websocket of `test_db`, optionally logged in.
    fn new(sid: &str, uid: Option<i64>) -> Arc<MockWebsocket> {
        let mut data = Object::new();
        match uid {
            Some(uid) => {
                data.insert("uid".into(), Value::from(uid));
            }
            None => {
                data.insert("uid".into(), null);
            }
        }
        Arc::new(MockWebsocket {
            db: "test_db",
            session: Mutex::new(Session::new(data, sid, false)),
            state: Mutex::new(ConnectionState::OPEN),
            sent: Mutex::new(Vec::new()),
            closed: Mutex::new(Vec::new()),
        })
    }

    /// The ids of the notifications received through `send` (the payloads
    /// are `orjson.dumps(notifications)` lists).
    fn sent_ids(&self) -> Vec<i64> {
        let sent = self.sent.lock().unwrap();
        let mut ids = Vec::new();
        for payload in sent.iter() {
            let notifications = orjson::loads(payload).unwrap();
            for notification in notifications.as_slice().unwrap() {
                ids.push(notification.get("id").and_then(Value::to_i64).unwrap());
            }
        }
        ids
    }
}

impl BusWebsocket for MockWebsocket {
    fn db(&self) -> &str {
        self.db
    }

    fn session(&self) -> Session {
        self.session.lock().unwrap().clone()
    }

    fn set_session(&self, session: Session) {
        *self.session.lock().unwrap() = session;
    }

    fn state(&self) -> ConnectionState {
        *self.state.lock().unwrap()
    }

    fn close(&self, code: CloseCode) {
        self.closed.lock().unwrap().push(code.as_u16());
    }

    fn send(&self, payload: &[u8], opcode: Opcode) -> OdooResult<()> {
        assert_eq!(opcode, Opcode::TEXT, "the dispatcher sends text frames");
        if self.state() != ConnectionState::OPEN {
            return Err(invalid_state("Trying to send a frame on a closed socket"));
        }
        self.sent.lock().unwrap().push(payload.to_vec());
        Ok(())
    }
}

/// A dispatcher that will not try to start its threads in the tests
/// (`_ensure_started` is the task-spawner seam): pre-mark it as started.
fn test_dispatcher() -> BusDispatcher {
    let dispatcher = BusDispatcher::new();
    dispatcher.started.store(true, Ordering::SeqCst);
    dispatcher
}

/// A notification dict `{"id": ..., "message": ...}`.
fn notification(id: i64) -> Object {
    let mut object = Object::new();
    object.insert("id".into(), Value::from(id));
    object.insert("message".into(), v!({"type": "notification_type"}));
    object
}

/// How many seconds ago an `Instant` was.
fn seconds_ago(seconds: f64) -> Instant {
    Instant::now()
        .checked_sub(Duration::from_secs_f64(seconds))
        .unwrap_or_else(Instant::now)
}

/// The channel of the tests, tuplified.
fn test_channel(name: &str) -> Value {
    v!(("test_db", name))
}

// ---------------------------------------------------------------------------
// ChannelTopic: history and dispatching
// ---------------------------------------------------------------------------

/// `_update_history`: the ids are kept sorted, the expired prefix is
/// trimmed and `last_fetched_id` advances to the last trimmed id — never
/// past an id that is still in the history.
#[test]
fn test_update_history_trims_expired_prefix() {
    let topic = ChannelTopic::new(test_channel("foo"), 2);
    // last id 2, history [(3, 12s), (6, 11s), (7, 7s)] — 3 and 6 are past
    // the 10s threshold, 7 is not.
    {
        let mut state = topic.lock();
        state.history = vec![(3, seconds_ago(12.0)), (6, seconds_ago(11.0)), (7, seconds_ago(7.0))];
    }
    // dispatch notification 8 (sorted after the whole history)
    let notifications = [notification(8)];
    topic._update_history(&notifications.iter().collect::<Vec<_>>());
    let state = topic.lock();
    // 8 is appended sorted; the expired prefix (3, 6) is trimmed...
    let history_ids: Vec<i64> = state.history.iter().map(|(id, _)| *id).collect();
    assert_eq!(history_ids, [7, 8], "8 was appended sorted, the expired 3 and 6 were trimmed");
    // ... and `last_fetched_id` advanced to 6, never to 7 (still held back)
    assert_eq!(state.last_fetched_id, 6);
    drop(state);
    // `excluded_ids` is the remaining history
    assert_eq!(topic.excluded_ids(), [7, 8].into_iter().collect::<HashSet<i64>>());
}

/// `_update_history` never trims an id above `last_fetched_id`: 7 stays in
/// the history until 4 (inserted before it) ages out too — a fresh id
/// blocks the prefix scan at its position.
#[test]
fn test_update_history_keeps_unexpired_ids() {
    let topic = ChannelTopic::new(test_channel("foo"), 2);
    {
        let mut state = topic.lock();
        state.history = vec![(7, seconds_ago(7.0))];
    }
    let notifications = [notification(5)];
    topic._update_history(&notifications.iter().collect::<Vec<_>>());
    let state = topic.lock();
    // nothing expired (7 is 7s old, 5 is fresh): no trim, no advance
    let history_ids: Vec<i64> = state.history.iter().map(|(id, _)| *id).collect();
    assert_eq!(history_ids, [5, 7]);
    assert_eq!(state.last_fetched_id, 2);
    // `excluded_ids` is the whole history
    let excluded: HashSet<i64> = state.history.iter().map(|(id, _)| *id).collect();
    drop(state);
    assert_eq!(topic.excluded_ids(), excluded);
}

/// `dispatch_notifications`: the waiting-room websockets are caught up from
/// their own starting point, the full subscribers receive only the new
/// range, and the history is updated.
#[test]
fn test_dispatch_notifications_waiting_room_and_subscribers() {
    let topic = ChannelTopic::new(test_channel("foo"), 10);
    let subscriber = MockWebsocket::new("sub", None);
    let waiting = MockWebsocket::new("wait", None);
    {
        let mut state = topic.lock();
        state.websockets.insert(WebsocketKey::of(subscriber.clone()), subscriber.clone());
        state.waiting_room_snapshot.insert(WebsocketKey::of(waiting.clone()), 5);
    }
    let notifications: Vec<Object> = (6..=12).map(notification).collect();
    topic.dispatch_notifications(&notifications).unwrap();

    // the waiting websocket caught up from its own id 5: everything
    assert_eq!(waiting.sent_ids(), [6, 7, 8, 9, 10, 11, 12]);
    // the subscriber only gets what is new since 10
    assert_eq!(subscriber.sent_ids(), [11, 12]);
    // the history now holds the dispatched new range, so they are excluded
    assert_eq!(topic.excluded_ids(), [11, 12].into_iter().collect::<HashSet<i64>>());

    // a second dispatch of the same range sends nothing new to the
    // subscriber (the ids are below `last_fetched_id` or excluded)
    topic.dispatch_notifications(&notifications).unwrap();
    assert_eq!(subscriber.sent_ids(), [11, 12]);
}

/// `dispatch_notifications` filters the ids within the safety window
/// (`excluded_ids`) out of the new range.
#[test]
fn test_dispatch_notifications_excluded_ids() {
    let topic = ChannelTopic::new(test_channel("foo"), 5);
    let subscriber = MockWebsocket::new("sub", None);
    {
        let mut state = topic.lock();
        state.websockets.insert(WebsocketKey::of(subscriber.clone()), subscriber.clone());
        // 6 and 7 were dispatched in the safety window (out-of-order commits)
        state.history = vec![(6, seconds_ago(1.0)), (7, seconds_ago(1.0))];
    }
    let notifications: Vec<Object> = [4, 6, 7, 8].iter().map(|&id| notification(id)).collect();
    topic.dispatch_notifications(&notifications).unwrap();
    // the new range starts after 5; 6 and 7 are excluded (already sent)
    assert_eq!(subscriber.sent_ids(), [8]);
}

/// `dispatch_notifications` with nothing to do is a no-op, and a waiting
/// websocket already up to date is not sent anything.
#[test]
fn test_dispatch_notifications_noops() {
    let topic = ChannelTopic::new(test_channel("foo"), 10);
    let subscriber = MockWebsocket::new("sub", None);
    {
        let mut state = topic.lock();
        state.websockets.insert(WebsocketKey::of(subscriber.clone()), subscriber.clone());
        state.waiting_room_snapshot.insert(WebsocketKey::of(subscriber.clone()), 10);
    }
    // empty notifications
    topic.dispatch_notifications(&[]).unwrap();
    // nothing new since 10
    let notifications: Vec<Object> = (8..=10).map(notification).collect();
    topic.dispatch_notifications(&notifications).unwrap();
    assert!(subscriber.sent_ids().is_empty());
}

/// `_forward_notifications` sends one serialized payload per websocket and
/// ignores the closed websockets (`InvalidStateException`).
#[test]
fn test_forward_notifications_closes_ignored() {
    let open_ws = MockWebsocket::new("open", None);
    let closed_ws = MockWebsocket::new("closed", None);
    *closed_ws.state.lock().unwrap() = ConnectionState::CLOSED;
    let notifications = [notification(1)];
    let websockets: Vec<Arc<dyn BusWebsocket>> =
        vec![closed_ws.clone(), open_ws.clone()];
    ChannelTopic::_forward_notifications(&notifications.iter().collect::<Vec<_>>(), websockets)
        .unwrap();
    // the open websocket got the payload, the closed one was skipped
    assert_eq!(open_ws.sent_ids(), [1]);
    assert!(closed_ws.sent_ids().is_empty());
    let payload = open_ws.sent.lock().unwrap()[0].clone();
    let parsed = orjson::loads(&payload).unwrap();
    let expected = v!([v!({"id": 1, "message": v!({"type": "notification_type"})})]);
    assert_eq!(parsed, expected);
}

/// `DispatchState` keeps the Python enum values.
#[test]
fn test_dispatch_state_values() {
    assert_eq!(DispatchState::IDLE.as_str(), "IDLE");
    assert_eq!(DispatchState::QUEUED.as_str(), "QUEUED");
    assert_eq!(DispatchState::IN_FLIGHT.as_str(), "IN_FLIGHT");
    assert_eq!(DispatchState::DIRTY.as_str(), "DIRTY");
}

// ---------------------------------------------------------------------------
// The dispatcher state machine
// ---------------------------------------------------------------------------

/// `subscribe`: a fresh websocket goes to the waiting room, the topic is
/// queued (the dbname enters the pending queue once), a re-subscription is
/// a no-op for the waiting room.
#[test]
fn test_subscribe_queues_topic() {
    let dispatcher = test_dispatcher();
    let websocket = MockWebsocket::new("ws1", None);
    dispatcher.subscribe(&[test_channel("foo")], 5, websocket.clone());

    let websocket_key = WebsocketKey::of(websocket.clone());
    let topic = {
        let state = dispatcher.state_lock();
        let topic = state
            .topic_by_channel
            .get(&ChannelKey::of(&test_channel("foo")))
            .expect("the topic was created")
            .clone();
        assert_eq!(topic.state(), DispatchState::QUEUED);
        assert_eq!(topic.lock().waiting_room.get(&websocket_key), Some(&5));
        topic
    };
    // the pending queue holds the dbname once
    assert_eq!(dispatcher.pending_dbname_queue.len(), 1);

    // re-subscribing to the same channel keeps the waiting room intact and
    // does not queue the db again
    dispatcher.subscribe(&[test_channel("foo"), test_channel("foo")], 9, websocket.clone());
    let state = dispatcher.state_lock();
    assert_eq!(topic.lock().waiting_room.get(&websocket_key), Some(&5), "the original start kept");
    assert_eq!(state.pending_topics_by_db["test_db"].len(), 1);
    drop(state);
    assert_eq!(dispatcher.pending_dbname_queue.len(), 1);
}

/// `subscribe` with no channel unsubscribes (the Python early return).
#[test]
fn test_subscribe_empty_unsubscribes() {
    let dispatcher = test_dispatcher();
    let websocket = MockWebsocket::new("ws1", None);
    let websocket_key = WebsocketKey::of(websocket.clone());
    dispatcher.subscribe(&[test_channel("foo")], 5, websocket.clone());
    assert!(dispatcher.state_lock().topics_by_websocket.contains_key(&websocket_key));

    dispatcher.subscribe(&[], 5, websocket);
    let state = dispatcher.state_lock();
    assert!(!state.topics_by_websocket.contains_key(&websocket_key));
    assert!(state.topic_by_channel.is_empty(), "the topic was dropped with its last websocket");
}

/// `subscribe` replacing the channels drops the topics that are no longer
/// subscribed.
#[test]
fn test_subscribe_replaces_channels() {
    let dispatcher = test_dispatcher();
    let websocket = MockWebsocket::new("ws1", None);
    dispatcher.subscribe(&[test_channel("foo"), test_channel("bar")], 5, websocket.clone());
    let foo_key = ChannelKey::of(&test_channel("foo"));
    assert!(dispatcher.state_lock().topic_by_channel.contains_key(&foo_key));

    dispatcher.subscribe(&[test_channel("bar")], 5, websocket);
    let state = dispatcher.state_lock();
    assert!(!state.topic_by_channel.contains_key(&foo_key), "foo was dropped");
    let bar_topic =
        state.topic_by_channel.get(&ChannelKey::of(&test_channel("bar"))).unwrap().clone();
    drop(state);
    // the bar topic survived, still queued for its waiting room
    assert_eq!(bar_topic.state(), DispatchState::QUEUED);
    assert!(!bar_topic.lock().waiting_room.is_empty());
}

/// `claim` marks the pending topics `IN_FLIGHT` and swaps the waiting room
/// into a snapshot; websockets subscribing during the flight go to the
/// (fresh) waiting room and mark the topic dirty on NOTIFY.
#[test]
fn test_claim_and_notify_dirty() {
    let dispatcher = test_dispatcher();
    let ws1 = MockWebsocket::new("ws1", None);
    dispatcher.subscribe(&[test_channel("foo")], 5, ws1.clone());

    let topics = dispatcher._claim("test_db");
    assert_eq!(topics.len(), 1);
    let topic = &topics[0];
    assert_eq!(topic.state(), DispatchState::IN_FLIGHT);
    let ws1_key = WebsocketKey::of(ws1.clone());
    {
        let state = topic.lock();
        assert!(state.waiting_room_snapshot.contains_key(&ws1_key));
        assert!(state.waiting_room.is_empty(), "the waiting room was swapped out");
    }
    // the worker drains the dbname from the queue before claiming
    assert_eq!(
        dispatcher.pending_dbname_queue.get_timeout(Duration::from_millis(20)),
        Some("test_db".to_string()),
    );

    // a websocket subscribing while the topic is in flight: waiting room +
    // DIRTY, and not queued again
    let ws2 = MockWebsocket::new("ws2", None);
    dispatcher.subscribe(&[test_channel("foo")], 7, ws2.clone());
    assert_eq!(topic.state(), DispatchState::DIRTY);
    {
        let state = topic.lock();
        assert_eq!(state.waiting_room.get(&WebsocketKey::of(ws2)), Some(&7));
    }
    assert_eq!(dispatcher.pending_dbname_queue.len(), 0, "IN_FLIGHT topics are not re-queued");

    // a NOTIFY while in flight just re-marks DIRTY
    let payload = orjson::dumps(&v!([v!(["test_db", "foo"])])).unwrap();
    dispatcher.queue_notified_channels(&payload);
    assert_eq!(topic.state(), DispatchState::DIRTY);
    assert_eq!(dispatcher.pending_dbname_queue.len(), 0);

    // the claim of a db without pending topics is empty
    assert!(dispatcher._claim("test_db").is_empty());
    assert!(dispatcher._claim("other_db").is_empty());
}

/// `release_claims` with `rollback=false`: the snapshot websockets are
/// promoted to full subscribers, a DIRTY topic is re-queued, a clean one
/// goes back to IDLE.
#[test]
fn test_release_claims_promotes_and_requeues() {
    let dispatcher = test_dispatcher();
    let ws1 = MockWebsocket::new("ws1", None);
    dispatcher.subscribe(&[test_channel("foo")], 5, ws1.clone());
    let topics = dispatcher._claim("test_db");
    let topic = topics[0].clone();
    let ws1_key = WebsocketKey::of(ws1);
    // the worker drains the dbname from the queue before claiming
    assert_eq!(
        dispatcher.pending_dbname_queue.get_timeout(Duration::from_millis(20)),
        Some("test_db".to_string()),
    );

    // mark dirty like a NOTIFY during the flight, then release
    topic.set_state(DispatchState::DIRTY);
    dispatcher._release_claims("test_db", &topics, false);

    // a dirty topic ends up re-queued (the Python sets IDLE and
    // `_queue_topic` sets QUEUED again right away)
    assert_eq!(topic.state(), DispatchState::QUEUED);
    {
        let state = topic.lock();
        assert!(state.waiting_room_snapshot.is_empty());
        assert!(state.websockets.contains_key(&ws1_key), "the waiting websocket was promoted");
        assert!(state.waiting_room.is_empty());
    }
    // the topic is still subscribed by ws1: not dropped, and re-queued
    // because it was dirty
    assert!(dispatcher.state_lock().topic_by_channel.contains_key(&topic.channel_key()));
    assert_eq!(
        dispatcher.pending_dbname_queue.get_timeout(Duration::from_millis(20)),
        Some("test_db".to_string()),
        "the dirty topic was re-queued"
    );

    // claim and release again without dirt: IDLE, no re-queue
    let topics = dispatcher._claim("test_db");
    dispatcher._release_claims("test_db", &topics, false);
    assert_eq!(topic.state(), DispatchState::IDLE);
    assert_eq!(dispatcher.pending_dbname_queue.len(), 0);
}

/// `release_claims` with `rollback=true`: the snapshot is restored into the
/// waiting room and the topic is re-queued for a retry.
#[test]
fn test_release_claims_rollback() {
    let dispatcher = test_dispatcher();
    let ws1 = MockWebsocket::new("ws1", None);
    dispatcher.subscribe(&[test_channel("foo")], 5, ws1.clone());
    let topics = dispatcher._claim("test_db");
    let topic = &topics[0];
    let ws1_key = WebsocketKey::of(ws1.clone());

    dispatcher._release_claims("test_db", &topics, true);
    assert_eq!(topic.state(), DispatchState::QUEUED, "rolled back topics are retried");
    {
        let state = topic.lock();
        assert!(state.websockets.is_empty(), "not promoted on rollback");
        assert_eq!(state.waiting_room.get(&ws1_key), Some(&5), "the snapshot was restored");
        assert!(state.waiting_room_snapshot.is_empty());
    }

    // a websocket that left during the claim is not restored (dead
    // subscription)
    let ws1_handle: Arc<dyn BusWebsocket> = ws1.clone();
    dispatcher.unsubscribe(&ws1_handle);
    let claimed = dispatcher._claim("test_db");
    dispatcher._release_claims("test_db", &claimed, true);
    let state = dispatcher.state_lock();
    assert!(state.topic_by_channel.is_empty(), "nothing left: the topic was dropped");
}

/// `unsubscribe` during a claim removes the websocket from the snapshot
/// (`_kick_invalid_sessions`'s
/// `topic._waiting_room_snapshot.pop(websocket, None)`).
#[test]
fn test_kick_removes_snapshot_entries() {
    let dispatcher = test_dispatcher();
    let ws1 = MockWebsocket::new("ws1", None);
    dispatcher.subscribe(&[test_channel("foo")], 5, ws1.clone());
    let topics = dispatcher._claim("test_db");
    let topic = &topics[0];

    let ws1_key = WebsocketKey::of(ws1);
    topic.remove_waiting_room_snapshot(&ws1_key);
    dispatcher._release_claims("test_db", &topics, true);
    // ws1 left and was not restored: the topic is dropped
    assert!(dispatcher.state_lock().topic_by_channel.is_empty());
}

/// `queue_notified_channels`: an unknown channel is ignored, a queued one
/// stays queued, a malformed payload is dropped with a warning.
#[test]
fn test_queue_notified_channels() {
    let dispatcher = test_dispatcher();
    let websocket = MockWebsocket::new("ws1", None);
    dispatcher.subscribe(&[test_channel("foo")], 5, websocket);

    // an unknown channel: nothing happens
    let unknown = orjson::dumps(&v!([v!(["test_db", "unknown"])])).unwrap();
    dispatcher.queue_notified_channels(&unknown);
    assert_eq!(dispatcher.pending_dbname_queue.len(), 1);

    // a channel of another database never matches a topic
    let other_db = orjson::dumps(&v!([v!(["other_db", "foo"])])).unwrap();
    dispatcher.queue_notified_channels(&other_db);
    assert_eq!(dispatcher.pending_dbname_queue.len(), 1);

    // malformed payloads (bad json, an unhashable channel, an empty
    // channel, a non-list payload) are ignored with a warning
    dispatcher.queue_notified_channels(b"{not json");
    dispatcher.queue_notified_channels(&orjson::dumps(&v!({"unhashable": 1})).unwrap());
    dispatcher.queue_notified_channels(&orjson::dumps(&v!([v!([])])).unwrap());
    dispatcher.queue_notified_channels(&orjson::dumps(&v!(3)).unwrap());
    assert_eq!(dispatcher.pending_dbname_queue.len(), 1);
    assert_eq!(dispatcher.state_lock().topic_by_channel.len(), 1);
}

/// `_fetch_parameters` groups the topics by their fetch origin: the last
/// fetched id for a plain topic (its history excluded), the lowest
/// waiting-room id when a snapshot exists (nothing excluded).
#[test]
fn test_fetch_parameters() {
    let dispatcher = test_dispatcher();
    let plain = ChannelTopic::new(test_channel("plain"), 10);
    plain.lock().history = vec![(5, Instant::now()), (6, Instant::now())];
    let with_waiting = ChannelTopic::new(test_channel("waiting"), 40);
    with_waiting
        .lock()
        .waiting_room_snapshot
        .insert(WebsocketKey::of(MockWebsocket::new("w", None)), 3);

    let (grouped, ignore_ids) = dispatcher._fetch_parameters(&[plain, with_waiting]);
    assert_eq!(grouped.len(), 2);
    let plain_entry = grouped
        .iter()
        .find(|(last_id, _)| *last_id == 10)
        .expect("the plain topic fetches from its last fetched id");
    assert_eq!(plain_entry.1, vec![test_channel("plain")]);
    let waiting_entry = grouped
        .iter()
        .find(|(last_id, _)| *last_id == 3)
        .expect("the waiting-room topic fetches from the lowest snapshot id");
    assert_eq!(waiting_entry.1, vec![test_channel("waiting")]);
    // the safety window of the plain topic (5, 6) is excluded; nothing is
    // excluded for the waiting-room fetch
    assert_eq!(ignore_ids.len(), 2);
    assert!(ignore_ids.contains(&v!(5)) && ignore_ids.contains(&v!(6)));

    // topics sharing a fetch origin are grouped on one row
    let a = ChannelTopic::new(test_channel("a"), 7);
    let b = ChannelTopic::new(test_channel("b"), 7);
    let (grouped, _) = dispatcher._fetch_parameters(&[a, b]);
    assert_eq!(grouped, vec![(7, vec![test_channel("a"), test_channel("b")])]);
}

/// `_dispatch` hands each topic its channel's notifications (an empty map
/// is a no-op).
#[test]
fn test_dispatch_maps_channels() {
    let dispatcher = test_dispatcher();
    let foo = ChannelTopic::new(test_channel("foo"), 0);
    let bar = ChannelTopic::new(test_channel("bar"), 0);
    let foo_ws = MockWebsocket::new("foo_ws", None);
    foo.lock().websockets.insert(WebsocketKey::of(foo_ws.clone()), foo_ws.clone());

    let mut by_channel = NotificationsByChannel::new();
    by_channel.push_notification(&test_channel("foo"), notification(1));
    by_channel.push_notification(&test_channel("bar"), notification(2));
    dispatcher._dispatch(&[foo, bar.clone()], &by_channel).unwrap();
    assert_eq!(foo_ws.sent_ids(), [1]);

    // an empty map: nothing dispatched
    let empty = NotificationsByChannel::new();
    dispatcher._dispatch(&[bar], &empty).unwrap();
    assert_eq!(foo_ws.sent_ids(), [1]);
}

/// `_worker_loop` and `_listener_loop` need the server runtime (task
/// spawning, a LISTEN/NOTIFY client, async timers); they are integration
/// seams documented in the status file, exercised end to end there.
#[test]
#[ignore = "needs the server runtime (task spawner, LISTEN/NOTIFY, async timer)"]
fn test_worker_and_listener_loops() {
    // `_worker_loop` claims, kicks, fetches and dispatches; `_run_with_retry`
    // retries with the BATCH/ERROR delays; `_listener_loop` queues the
    // notified channels. `_kick_invalid_sessions` needs PostgreSQL and a
    // loaded `res.users` registry (test_websocket_check_session.py).
}

// ---------------------------------------------------------------------------
// Small pieces
// ---------------------------------------------------------------------------

/// `get_reserved_cursor_ratio`: the env var wins, a non-float falls back to
/// the default with a warning, no env var means the default.
#[test]
fn test_get_reserved_cursor_ratio() {
    // no env var: the default
    std::env::remove_var("ODOO_BUS_RESERVE_CURSORS_RATIO");
    assert_eq!(get_reserved_cursor_ratio(0.3), 0.3);

    // a valid float
    std::env::set_var("ODOO_BUS_RESERVE_CURSORS_RATIO", "0.5");
    assert_eq!(get_reserved_cursor_ratio(0.3), 0.5);

    // garbage: the default
    std::env::set_var("ODOO_BUS_RESERVE_CURSORS_RATIO", "not a float");
    assert_eq!(get_reserved_cursor_ratio(0.3), 0.3);
    std::env::remove_var("ODOO_BUS_RESERVE_CURSORS_RATIO");
}

/// The pending queue: `put`/`get_timeout` in order, `None` on timeout.
#[test]
fn test_pending_queue() {
    let queue = PendingQueue::new();
    assert_eq!(queue.get_timeout(Duration::from_millis(20)), None);
    queue.put("db1".to_string());
    queue.put("db2".to_string());
    assert_eq!(queue.get_timeout(Duration::from_millis(20)), Some("db1".to_string()));
    assert_eq!(queue.get_timeout(Duration::from_millis(20)), Some("db2".to_string()));
    assert_eq!(queue.get_timeout(Duration::from_millis(20)), None);
}

/// The stop event: `set`/`is_set`/`wait` (a set event returns immediately).
#[test]
fn test_stop_event() {
    let event = StopEvent::new();
    assert!(!event.is_set());
    assert!(!event.wait(Duration::from_millis(20)), "timed out, still unset");
    event.set();
    assert!(event.is_set());
    assert!(event.wait(Duration::from_millis(20)));
}

/// `stop_event()` returns the process-wide event of the module
/// (`stop_event = threading.Event()`): setting it through the accessor is
/// visible through it.
#[test]
fn test_stop_event_is_global() {
    let event = stop_event();
    event.set();
    assert!(stop_event().is_set());
}
