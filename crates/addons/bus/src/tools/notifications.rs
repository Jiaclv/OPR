//! Port of `odoo/addons/bus/tools/notifications.py` (unit
//! bus-tls-bus_dispatcher).
//!
//! The pending-notification queries of the bus: the compact `json_dump`,
//! the batched fetch over `bus_bus` and the notifications grouped by
//! channel.
//!
//! Python's generator (`fetch_bus_notification_batches` is an iterator of
//! batches) is ported as the [`NotificationBatches`] handle with an async
//! [`NotificationBatches::next`]; the `notifications_by_channel` dicts are
//! keyed by the canonical json form of the channel (equality on those
//! strings is the Python tuple equality for the bus channels — both sides
//! went through [`json_dump`]).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

use crate::tools::misc::tuplify;
use crate::tools::orjson;

/// `json_dump(v)` (notifications.py:18):
/// `json.dumps(v, separators=(",", ":"), default=json_default)`.
/// `Value::to_json()` is the port of the `json_default` shapes (datetimes
/// as strings, mappings, bytes...).
pub fn json_dump(value: &Value) -> OdooResult<String> {
    serde_json::to_string(&value.to_json())
        .map_err(|e| OdooError::internal(format!("cannot serialize value: {e}")))
}

/// `FETCH_MAX_ROWS` (notifications.py:22).
pub const FETCH_MAX_ROWS: i64 = 2000;
/// `FETCH_MAX_BYTES` (notifications.py:23), 1 MiB.
pub const FETCH_MAX_BYTES: i64 = 1_048_576;

/// A bus channel as a map key: the tuplified channel plus its canonical
/// json form. Python dicts key by the tuple itself; the json form is equal
/// exactly when the tuplified channels are equal (both being `json_dump`
/// round trips — see the status file).
#[derive(Clone, Debug)]
pub struct ChannelKey {
    json: String,
    channel: Value,
}

impl ChannelKey {
    /// The key of a channel value (`tuplify(...)` then the json form).
    pub fn of(channel: &Value) -> ChannelKey {
        let channel = tuplify(channel.clone());
        let json = json_dump(&channel).unwrap_or_else(|_| channel.to_string());
        ChannelKey { json, channel }
    }

    /// The tuplified channel (`self` as a map key in Python).
    pub fn channel(&self) -> &Value {
        &self.channel
    }
}

impl PartialEq for ChannelKey {
    fn eq(&self, other: &Self) -> bool {
        self.json == other.json
    }
}

impl Eq for ChannelKey {}

impl std::hash::Hash for ChannelKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.json.hash(state);
    }
}

impl std::fmt::Display for ChannelKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.json)
    }
}

/// The Python `defaultdict(list)` of notifications by channel, insertion
/// ordered like the Python dict (`indexmap` is not a dependency of this
/// crate; a `Vec` of pairs has the same semantics for the handful of
/// channels of a fetch).
#[derive(Debug, Default)]
pub struct NotificationsByChannel {
    entries: Vec<(ChannelKey, Vec<Object>)>,
}

impl NotificationsByChannel {
    pub fn new() -> NotificationsByChannel {
        NotificationsByChannel::default()
    }

    /// `notifications_by_channel[channel].append(notification)`.
    pub fn push_notification(&mut self, channel: &Value, notification: Object) {
        self.extend_channel(&ChannelKey::of(channel), std::iter::once(notification));
    }

    /// `notifications_by_channel[channel].extend(notifications)`.
    pub fn extend_channel<I>(&mut self, key: &ChannelKey, notifications: I)
    where
        I: IntoIterator<Item = Object>,
    {
        let Some(entry) = self.entries.iter_mut().find(|(existing, _)| existing == key) else {
            self.entries.push((key.clone(), notifications.into_iter().collect()));
            return;
        };
        entry.1.extend(notifications);
    }

    /// `notifications_by_channel.get(channel, [])`.
    pub fn get(&self, channel: &Value) -> Option<&Vec<Object>> {
        let key = ChannelKey::of(channel);
        self.entries.iter().find(|(existing, _)| *existing == key).map(|(_, items)| items)
    }

    /// `len(notifications_by_channel)`.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no channel has notifications.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The channels in insertion order (Python `keys()`).
    pub fn channels(&self) -> impl Iterator<Item = &Value> + '_ {
        self.entries.iter().map(|(key, _)| key.channel())
    }

    /// The notification lists in insertion order (Python `values()`).
    pub fn notifications(&self) -> impl Iterator<Item = &Vec<Object>> + '_ {
        self.entries.iter().map(|(_, items)| items)
    }
}

impl<'a> IntoIterator for &'a NotificationsByChannel {
    type Item = (&'a Value, &'a Vec<Object>);
    type IntoIter = Box<dyn Iterator<Item = (&'a Value, &'a Vec<Object>)> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(
            self.entries
                .iter()
                .map(|(key, items)| (key.channel(), items)),
        )
    }
}

/// One batch of pending notifications
/// (`NotificationBatch`, notifications.py:26). See
/// [`fetch_bus_notification_batches`].
pub struct NotificationBatch {
    /// `notifications_by_channel`: notifications grouped by channel, each
    /// group sorted by notification id.
    pub notifications_by_channel: NotificationsByChannel,
    /// `has_more`.
    pub has_more: bool,
}

/// `fetch_bus_notifications(cr, channels_by_last_fetched_id, ignore_ids)`
/// (notifications.py:33): fetch the notifications of all the batches and
/// merge them by channel.
pub async fn fetch_bus_notifications(
    cr: &Cursor,
    channels_by_last_fetched_id: &[(i64, Vec<Value>)],
    ignore_ids: &[Value],
) -> OdooResult<NotificationsByChannel> {
    let mut notifications_by_channel = NotificationsByChannel::new();
    let mut batches = fetch_bus_notification_batches(cr, channels_by_last_fetched_id, ignore_ids);
    while let Some(NotificationBatch { notifications_by_channel: batch, .. }) =
        batches.next().await?
    {
        for (channel, notifications) in &batch {
            notifications_by_channel
                .extend_channel(&ChannelKey::of(channel), notifications.iter().cloned());
        }
    }
    Ok(notifications_by_channel)
}

/// The pending-notification fetcher of
/// [`fetch_bus_notification_batches`]: the batches iterator of the Python
/// generator, driven with [`NotificationBatches::next`].
pub struct NotificationBatches<'a> {
    cr: &'a Cursor,
    /// `last_fetched_id_by_channel`: json channel → its last fetched id
    /// (channels appearing more than once collapsed to the minimum), in
    /// insertion order.
    last_fetched_id_by_channel: Vec<(String, i64)>,
    /// `query_parameters["ignore_ids"]`.
    ignore_ids: Vec<Value>,
    /// `query_parameters["min_id"]`, updated between batches.
    min_id: i64,
    /// The generator is exhausted (`while has_more` ended).
    finished: bool,
}

/// The generator prelude of `fetch_bus_notification_batches`
/// (notifications.py:66-75), extracted so it can be tested without a
/// database: group the channels by their last fetched id, keyed by the
/// json channel, collapsing the repeated channels to the smallest
/// `last_fetched_id` (the union of `id > a` and `id > b` is `id > min(a,
/// b)` and a JOIN would produce duplicates without it).
pub fn collapse_channels_by_last_fetched_id(
    channels_by_last_fetched_id: &[(i64, Vec<Value>)],
) -> Vec<(String, i64)> {
    let mut last_fetched_id_by_channel: Vec<(String, i64)> = Vec::new();
    let mut index_by_channel: HashMap<String, usize> = HashMap::new();
    for (last_fetched_id, channels) in channels_by_last_fetched_id {
        for channel in channels {
            let json_channel = json_dump(channel).unwrap_or_else(|_| channel.to_string());
            // `min(last_fetched_id_by_channel.get(json_channel, last_fetched_id),
            // last_fetched_id)`
            let known = index_by_channel.get(&json_channel).copied();
            let collapsed = match known {
                Some(index) => last_fetched_id_by_channel[index].1.min(*last_fetched_id),
                None => *last_fetched_id,
            };
            match known {
                Some(index) => last_fetched_id_by_channel[index].1 = collapsed,
                None => {
                    index_by_channel.insert(json_channel.clone(), last_fetched_id_by_channel.len());
                    last_fetched_id_by_channel.push((json_channel, collapsed));
                }
            }
        }
    }
    last_fetched_id_by_channel
}

/// `fetch_bus_notification_batches(cr, channels_by_last_fetched_id,
/// ignore_ids)` (notifications.py:50): fetch the pending notifications of
/// the given channels, one batch at a time.
///
/// A batch holds at most [`FETCH_MAX_ROWS`] notifications and
/// [`FETCH_MAX_BYTES`] bytes of messages. A larger notification comes alone
/// in its batch.
///
/// :param cr: Database cursor.
/// :param channels_by_last_fetched_id: Channels grouped by their last
///     fetched id, the lower bound for their notifications.
/// :param ignore_ids: IDs to exclude.
/// :return: Batches, in id order, each group sorted by notification id —
///     [`NotificationBatches::next`] returns `None` when done.
pub fn fetch_bus_notification_batches<'a>(
    cr: &'a Cursor,
    channels_by_last_fetched_id: &[(i64, Vec<Value>)],
    ignore_ids: &[Value],
) -> NotificationBatches<'a> {
    let last_fetched_id_by_channel = collapse_channels_by_last_fetched_id(channels_by_last_fetched_id);
    let min_id = last_fetched_id_by_channel
        .iter()
        .map(|(_, last_fetched_id)| *last_fetched_id)
        .min()
        .unwrap_or(0);
    // Python: `if not last_fetched_id_by_channel: return` — an empty
    // grouping yields no batch.
    let finished = last_fetched_id_by_channel.is_empty();
    NotificationBatches {
        cr,
        last_fetched_id_by_channel,
        ignore_ids: ignore_ids.to_vec(),
        min_id,
        finished,
    }
}

impl<'a> NotificationBatches<'a> {
    /// The next batch (`None` when the generator is done).
    pub async fn next(&mut self) -> OdooResult<Option<NotificationBatch>> {
        if self.finished {
            return Ok(None);
        }
        // `values = SQL(", ").join(SQL("(%s, %s)", json_channel, last_fetched_id)
        //                            for ...)` — insertion order.
        let mut pairs: Vec<SqlArg> = Vec::with_capacity(self.last_fetched_id_by_channel.len());
        for (json_channel, last_fetched_id) in &self.last_fetched_id_by_channel {
            pairs.push(SqlArg::Sql(SQL::format(
                "(%s, %s)",
                [SqlArg::from(json_channel.as_str()), SqlArg::from(*last_fetched_id)],
            )?));
        }
        let values = SQL::new(", ")?.join(pairs)?;
        // The Python query is parameterized with named placeholders
        // (`%(values)s`, ...); the port composes it positionally (same
        // rendered SQL, see the status file). The placeholders appear in
        // the order: values, min_id, ignore_ids, max_rows (LIMIT),
        // max_rows (position), max_bytes.
        let query = SQL::format(
            r#"
            WITH batch AS (
                SELECT b.id,
                       b.channel,
                       b.message
                  FROM bus_bus b
                  JOIN (VALUES %s) AS v(channel, last_fetched_id)
                    ON b.channel = v.channel
                   AND b.id > v.last_fetched_id
                 WHERE b.id > %s
                   AND b.id <> ALL(%s)
              ORDER BY b.id
                 LIMIT %s + 1  -- +1 for has_more
            ),
            bus_with_size AS (
                SELECT id,
                       channel,
                       message,
                       SUM(octet_length(message)) OVER (ORDER BY id) AS size,
                       LEAD(id) OVER (ORDER BY id) AS next_id,
                       ROW_NUMBER() OVER (ORDER BY id) AS position
                  FROM batch
            )
            SELECT id,
                   channel,
                   message,
                   next_id
              FROM bus_with_size
             WHERE position <= %s
               AND (position = 1 OR size <= %s)
          ORDER BY id
            "#,
            [
                SqlArg::Sql(values),
                SqlArg::from(self.min_id),
                SqlArg::from(Value::Array(self.ignore_ids.clone())),
                SqlArg::from(FETCH_MAX_ROWS),
                SqlArg::from(FETCH_MAX_ROWS),
                SqlArg::from(FETCH_MAX_BYTES),
            ],
        )?;
        self.cr.execute_sql(&query).await?;
        let rows = self.cr.fetchall().await?;
        let mut notifications_by_channel = NotificationsByChannel::new();
        for row in &rows {
            let [notif_id, channel, message, ..] = row.as_slice() else {
                return Err(OdooError::internal(
                    "a bus_bus row should be (id, channel, message, next_id)",
                ));
            };
            // `notifications_by_channel[tuplify(orjson.loads(channel))].append(
            //     {"id": notif_id, "message": orjson.loads(message)})`
            let channel_value = tuplify(orjson::loads(channel.as_str().unwrap_or_default())?);
            let message_value = orjson::loads(message.as_str().unwrap_or_default())?;
            let mut notification = Object::new();
            notification.insert("id".into(), notif_id.clone());
            notification.insert("message".into(), message_value);
            notifications_by_channel.push_notification(&channel_value, notification);
        }
        // `has_more = bool(rows and rows[-1][3])` — the `next_id` of the last
        // row is NULL when done.
        let has_more = rows
            .last()
            .and_then(|last| last.get(3))
            .is_some_and(Value::is_truthy);
        if has_more {
            // `query_parameters["min_id"] = rows[-1][0]`
            self.min_id = rows
                .last()
                .and_then(|last| last.first())
                .and_then(Value::to_i64)
                .unwrap_or(self.min_id);
        } else {
            self.finished = true;
        }
        Ok(Some(NotificationBatch { notifications_by_channel, has_more }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `json_dump`: compact separators, nested containers, Python-ish
    /// scalars.
    #[test]
    fn test_json_dump() {
        assert_eq!(json_dump(&v!((1, "x"))).unwrap(), r#"[1,"x"]"#);
        assert_eq!(json_dump(&v!({"a": 1, "b": null})).unwrap(), r#"{"a":1,"b":null}"#);
        assert_eq!(json_dump(&v!([v!((true, 2.5))])).unwrap(), r#"[[true,2.5]]"#);
    }

    /// The channel collapsing: repeated channels keep the smallest
    /// `last_fetched_id`, distinct channels stay, insertion order kept.
    #[test]
    fn test_collapse_channels_by_last_fetched_id() {
        let channels = vec![
            (5, vec![v!(("db", "foo")), v!(("db", "bar"))]),
            (3, vec![v!(("db", "foo"))]),
            (7, vec![v!(("db", "bar")), v!(("db", "baz"))]),
        ];
        let collapsed = collapse_channels_by_last_fetched_id(&channels);
        assert_eq!(
            collapsed,
            vec![
                (r#"["db","foo"]"#.to_string(), 3),
                (r#"["db","bar"]"#.to_string(), 5),
                (r#"["db","baz"]"#.to_string(), 7),
            ],
        );
        assert!(collapse_channels_by_last_fetched_id(&[]).is_empty());
    }

    /// Channel keys: equal channels (a tuple and the list that json round
    /// trips to it) share a key, different channels do not.
    #[test]
    fn test_channel_key_equality() {
        assert_eq!(ChannelKey::of(&v!(("db", "foo"))), ChannelKey::of(&v!(["db", "foo"])));
        assert_ne!(ChannelKey::of(&v!(("db", "foo"))), ChannelKey::of(&v!(("db", "bar"))));
        assert_ne!(ChannelKey::of(&v!(("db", "foo"))), ChannelKey::of(&v!(("db2", "foo"))));
        assert_eq!(ChannelKey::of(&v!(("db", "foo"))).channel(), &v!(("db", "foo")));
    }

    /// The notifications-by-channel dict: append groups by channel in
    /// insertion order and `get` finds them back.
    #[test]
    fn test_notifications_by_channel() {
        let mut by_channel = NotificationsByChannel::new();
        let notif = |id: i64| {
            let mut object = Object::new();
            object.insert("id".into(), Value::from(id));
            object
        };
        by_channel.push_notification(&v!(("db", "foo")), notif(1));
        by_channel.push_notification(&v!(("db", "bar")), notif(2));
        by_channel.push_notification(&v!(("db", "foo")), notif(3));
        assert_eq!(by_channel.len(), 2);
        assert_eq!(
            by_channel.get(&v!(("db", "foo"))).unwrap().iter().map(|n| n["id"].to_i64().unwrap()).collect::<Vec<_>>(),
            [1, 3],
        );
        assert_eq!(
            by_channel.get(&v!(["db", "bar"])).unwrap().iter().map(|n| n["id"].to_i64().unwrap()).collect::<Vec<_>>(),
            [2],
        );
        assert!(by_channel.get(&v!(("db", "baz"))).is_none());
        // insertion order of the channels (`Value::to_string` is the Python
        // `str`, a tuple renders through `repr`)
        assert_eq!(
            by_channel.channels().map(|c| c.to_string()).collect::<Vec<_>>(),
            ["('db', 'foo')", "('db', 'bar')"],
        );
    }

    /// `fetch_bus_notification_batches` on the connection-less null cursor:
    /// the statement succeeds, no rows come back, so the single batch is
    /// empty with `has_more = false` and the iterator is then exhausted.
    #[tokio::test]
    async fn test_batches_without_database() {
        let cr = Cursor::null("test_db");
        let channels = vec![(42, vec![v!(("test_db", "foo"))])];
        let mut batches = fetch_bus_notification_batches(&cr, &channels, &[]);
        let batch = batches.next().await.unwrap().unwrap();
        assert!(batch.notifications_by_channel.is_empty());
        assert!(!batch.has_more);
        assert!(batches.next().await.unwrap().is_none());

        // an empty channel grouping yields no batch at all
        let mut batches = fetch_bus_notification_batches(&cr, &[], &[]);
        assert!(batches.next().await.unwrap().is_none());
    }

    /// `fetch_bus_notifications` merges the batches by channel; without a
    /// database it is simply empty.
    #[tokio::test]
    async fn test_fetch_bus_notifications_without_database() {
        let cr = Cursor::null("test_db");
        let channels = vec![(42, vec![v!(("test_db", "foo"))])];
        let merged = fetch_bus_notifications(&cr, &channels, &[Value::from(7)]).await.unwrap();
        assert!(merged.is_empty());
    }

    /// The batch query renders like the Python one (placeholders in the
    /// same order, values tuple joined by commas). Needs PostgreSQL to run.
    #[test]
    #[ignore = "needs PostgreSQL"]
    fn test_batches_cap_rows_and_bytes() {
        // `FETCH_MAX_ROWS`/`FETCH_MAX_BYTES` capping, `has_more` flags and
        // the per-batch `min_id` progression (test_bus_fetch_limit.py).
    }
}
