//! Port of `odoo/addons/bus/models: bus.py (184), bus_listener_mixin.py (25),
//! ir_attachment.py (11), ir_http.py (28), ir_model.py (36), ir_qweb.py (11),
//! ir_websocket.py (108), res_groups.py (8), res_partner.py (12),
//! res_users.py (8), res_users_settings.py (11)` (unit bus-mdl-bus).
//!
//! The bus table model (`bus.bus`), the `bus.listener.mixin`, the `_inherit`
//! extensions wiring the mixin into `ir.attachment` / `ir.http` / `ir.model` /
//! `ir.qweb` / `res.groups` / `res.partner` / `res.users` /
//! `res.users.settings`, and the `ir.websocket` model the websocket server
//! dispatches to (its server side is the unit bus-tls-websocket).
//!
//! Conventions forced by the `Value` boundary (see the status file):
//! - a record channel crosses the dynamic calls as `("model_name", id)` (the
//!   Python `models.Model` channel) or `("model_name", id, subchannel)` (the
//!   Python `(record, subchannel)` tuple); [`channel_with_db`] converts them
//!   to `(dbname, model_name, id[, subchannel])`, other values pass through;
//! - the `SKIP_NOTIFICATION` sentinel of `_prepare_payload` crosses as the
//!   string [`SKIP_NOTIFICATION`].

#[path = "bus/extensions.rs"]
pub mod extensions;
#[path = "bus/ir_websocket.rs"]
pub mod ir_websocket;
#[path = "bus/res_extensions.rs"]
pub mod res_extensions;

use std::env;
use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use odoo::config::config;
use odoo::sql_db::Cursor;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

/// `_logger = logging.getLogger(__name__)` (`odoo.addons.bus.models.bus`).
pub(super) fn logger() -> odoo::netsvc::Logger {
    odoo::netsvc::Logger::new("odoo.addons.bus.models.bus")
}

/// What a model call returned (`Ret` → `Value`), for the dynamic calls whose
/// result is used as a value.
pub(super) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} returned a recordset, expected a value"))),
    }
}

/// `DEFAULT_GC_RETENTION_SECONDS = 60 * 60 * 24` (bus.py:15).
pub const DEFAULT_GC_RETENTION_SECONDS: i64 = 60 * 60 * 24; // 24 hours

// custom function to call instead of default PostgreSQL's `pg_notify`
/// `ODOO_NOTIFY_FUNCTION = os.getenv('ODOO_NOTIFY_FUNCTION', 'pg_notify')`
/// (bus.py:18, read at import time in Python).
pub static ODOO_NOTIFY_FUNCTION: LazyLock<String> =
    LazyLock::new(|| env::var("ODOO_NOTIFY_FUNCTION").unwrap_or_else(|_| "pg_notify".into()));

/// `get_notify_payload_max_length(default=8000)` (bus.py:21).
pub fn get_notify_payload_max_length(default: i64) -> i64 {
    match env::var("ODOO_NOTIFY_PAYLOAD_MAX_LENGTH") {
        Ok(raw) => match raw.parse::<i64>() {
            Ok(length) => length,
            Err(_) => {
                logger().warning(format!(
                    "ODOO_NOTIFY_PAYLOAD_MAX_LENGTH has to be an integer, defaulting to {default} bytes"
                ));
                default
            }
        },
        Err(_) => default,
    }
}

/// max length in bytes for the NOTIFY query payload
/// (`NOTIFY_PAYLOAD_MAX_LENGTH`, bus.py:32).
pub static NOTIFY_PAYLOAD_MAX_LENGTH: LazyLock<i64> =
    LazyLock::new(|| get_notify_payload_max_length(8000));

/// Sentinel used by `_prepare_payload` to indicate the notification creation
/// should be aborted (bus.py:35, a unique `object()` in Python — it crosses
/// the `Value` boundary as this marker string).
pub const SKIP_NOTIFICATION: &str = "__bus_skip_notification__";

/// `bus.tools.notifications.json_dump` (notifications.py:18) — the compact
/// json dump with Odoo's `json_default` (unit bus-tls-notifications).
pub(super) fn json_dump(_value: &Value) -> OdooResult<String> {
    todo!("TODO(port): bus.py:131 uses bus.tools.notifications.json_dump (unit bus-tls-notifications)")
}

// ---------------------------------------------------------
// Bus
// ---------------------------------------------------------
/// `channel_with_db(dbname, channel)` (bus.py:41): prefix a channel with its
/// database, keeping the (dbname, model, id[, subchannel]) shape of record
/// channels.
pub fn channel_with_db(dbname: &str, channel: &Value) -> Value {
    // A record channel crosses the dynamic calls as ("model_name", id) — the
    // Python `isinstance(channel, models.Model)` arm — or ("model_name", id,
    // subchannel) — the Python `(channel[0], channel[1])` arm.
    if let Some(items) = channel.as_slice() {
        match items {
            [model, id] if model.as_str().is_some() && id.as_i64().is_some() => {
                return v!((dbname, model.clone(), id.clone()));
            }
            [model, id, sub] if model.as_str().is_some() && id.as_i64().is_some() => {
                return v!((dbname, model.clone(), id.clone(), sub.clone()));
            }
            _ => {}
        }
    }
    if let Some(s) = channel.as_str() {
        // Python: `isinstance(channel, str)`
        return v!((dbname, s));
    }
    channel.clone()
}

/// `get_notify_payloads(channels)` (bus.py:51): generates the json payloads
/// for the imbus NOTIFY. Splits recursively payloads that are too large.
///
/// :param list channels:
/// :return: list of payloads of json dumps
pub fn get_notify_payloads(channels: &Value) -> OdooResult<Vec<String>> {
    let items = channels.as_slice().unwrap_or_default();
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let payload = json_dump(channels)?;
    if items.len() == 1 || (payload.len() as i64) < *NOTIFY_PAYLOAD_MAX_LENGTH {
        return Ok(vec![payload]);
    }
    let pivot = items.len().div_ceil(2); // Python `math.ceil(len(channels) / 2)`
    let mut payloads = get_notify_payloads(&Value::from_vec(items[..pivot].to_vec()))?;
    payloads.extend(get_notify_payloads(&Value::from_vec(items[pivot..].to_vec()))?);
    Ok(payloads)
}

/// The `bus.bus` precommit hook of `_ensure_hooks` (bus.py:122 `create_bus`).
async fn create_bus_hook(this: Records) -> OdooResult<()> {
    let cr = this.env().cr().clone();
    let Some(Value::Array(pending)) = cr.precommit.data_pop("bus.bus.values") else {
        return Ok(());
    };
    let mut values: Vec<Value> = Vec::new();
    // the Python `OrderedSet` of the hook — an insertion-ordered set: an
    // `Object` (an `IndexMap<String, Value>`) keyed by the repr of the channel
    let mut channels: Object = Object::new();
    for entry in pending {
        let Some(items) = entry.as_slice() else {
            return Err(OdooError::internal(
                "a pending bus notification should be a (channel, notification_type, payload) tuple",
            ));
        };
        let channel = items[0].clone();
        let type_ = items[1].clone();
        let payload = items[2].clone();
        let formatted_payload = ret_value(
            this.call("_prepare_payload", &[payload], &Object::new()).await?,
            "bus.bus._prepare_payload",
        )?;
        if formatted_payload.as_str() == Some(SKIP_NOTIFICATION) {
            continue;
        }
        values.push(v!({
            "channel": json_dump(&channel)?,
            "message": json_dump(&v!({"type": type_, "payload": formatted_payload}))?,
        }));
        channels.insert(channel.py_repr(), channel);
    }
    if !values.is_empty() {
        let vals_list: Vec<Object> = values
            .into_iter()
            .map(|value| value.as_object().cloned().unwrap_or_default())
            .collect();
        this.sudo(true).create(vals_list).await?;
        let channel_values: Vec<Value> = channels.into_values().collect();
        this.call("_ensure_notify_hook", &[Value::from_vec(channel_values)], &Object::new()).await?;
    }
    Ok(())
}

/// The `bus.bus` postcommit hook of `_ensure_notify_hook` (bus.py:153
/// `notify`): notify the channels with the `ODOO_NOTIFY_FUNCTION` function,
/// on a connection of its own.
async fn notify_hook(this: Records) -> OdooResult<()> {
    let cr = this.env().cr().clone();
    let Some(Value::Array(channel_values)) = cr.postcommit.data_pop("bus.bus.channels") else {
        return Ok(());
    };
    let payloads = get_notify_payloads(&Value::from_vec(channel_values))?;
    if payloads.len() > 1 {
        logger().info(format!(
            "The imbus notification payload was too large, it's been split into {} payloads.",
            payloads.len()
        ));
    }
    // We have to wait until the notifications are commited in database.
    // When calling `NOTIFY imbus`, notifications will be fetched in the
    // bus table. If the transaction is not commited yet, there will be
    // nothing to fetch, and the websocket will return no notification.
    // Python: `with odoo.sql_db.db_connect(config['db_system']).cursor() as cr:`
    let db_system = config().get("db_system").to_string();
    let connection = odoo::sql_db::db_connect(&db_system, false, false)?;
    let notify_cr = connection.cursor(None).await?;
    notify_cr
        .autoclose(|notify_cr| {
            let payloads = payloads.clone();
            async move {
                for payload in &payloads {
                    let sql = SQL::format(
                        "SELECT %s('imbus', %s)",
                        [SqlArg::from(SQL::identifier(&ODOO_NOTIFY_FUNCTION)?), payload.as_str().into()],
                    )?;
                    notify_cr.execute_sql(&sql).await?;
                }
                Ok(())
            }
        })
        .await?;
    Ok(())
}

/// `class BusBus(models.Model)` (bus.py:71).
pub struct BusBus;

impl ModelDef for BusBus {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("bus.bus").description("Communication Bus")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("channel").string("Channel"),
            FieldDef::char("message").string("Message"),
            FieldDef::datetime("create_date").index(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.autovacuum
            Method::new("_gc_messages", _gc_messages).autovacuum(false),
            // @api.model
            Method::new("_sendone", _sendone).model(),
            Method::new("_prepare_payload", _prepare_payload),
            Method::new("_ensure_hooks", _ensure_hooks),
            Method::new("_ensure_notify_hook", _ensure_notify_hook),
            // @api.model
            Method::new("_poll", _poll).model(),
            Method::new("_bus_last_id", _bus_last_id),
        ]
    }
}

method! {
    /// `_gc_messages()` (bus.py:81).
    async fn _gc_messages(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let gc_retention_seconds = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call(
                    "get_int",
                    &[v!("bus.gc_retention_seconds"), Value::from(DEFAULT_GC_RETENTION_SECONDS)],
                    &Object::new(),
                )
                .await?,
            "ir.config_parameter.get_int",
        )?
        .to_i64()
        .unwrap_or(DEFAULT_GC_RETENTION_SECONDS);
        let timeout_ago = odoo_orm::fields_temporal::datetime_now() - chrono::Duration::seconds(gc_retention_seconds);
        // Direct SQL to avoid ORM overhead; this way we can delete millions of rows quickly.
        // This is a low-level table with no expected references, and doing this avoids
        // the need to split or reschedule this GC job.
        recs.env()
            .cr()
            .execute("DELETE FROM bus_bus WHERE create_date < %s", &[Value::from(timeout_ago)])
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_sendone(target, notification_type, message)` (bus.py:92).
    ///
    /// Low-level method to send ``notification_type`` and ``message`` to
    /// ``target``.
    ///
    /// Using ``_bus_send()`` from ``bus.listener.mixin`` is recommended for
    /// simplicity and security.
    ///
    /// When using ``_sendone`` directly, ``target`` (if str) should not be
    /// guessable by an attacker.
    async fn _sendone(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let target: Value = p.get("target", null)?;
        let notification_type: Value = p.get("notification_type", null)?;
        let message: Value = p.get("message", null)?;
        p.done()?;
        recs.call("_ensure_hooks", &[], &Object::new()).await?;
        let dbname = recs.env().cr().dbname().to_string();
        let channel = channel_with_db(&dbname, &target);
        if let Some(items) = channel.as_slice() {
            if items.len() == 3 && items[1].as_str() == Some("res.partner") {
                logger().warning(
                    "Sending bus notifications on res.partner records is deprecated.\
                     Partners do not receive notifications unless they have dedicated user(s).\
                     So please send on the expected res.users instead.",
                );
            }
        }
        recs.env().cr().precommit.data_mut(|data| {
            let entry = data.entry("bus.bus.values".to_string()).or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(pending) = entry {
                pending.push(Value::Tuple(vec![channel, notification_type, message]));
            }
        });
        Ok(Ret::None)
    }
}

method! {
    /// `_prepare_payload(payload)` (bus.py:111).
    ///
    /// Compute and return the final payload for a bus notification. This
    /// method is called **just before sending the notification**, allowing
    /// deferred computation. Return the `SKIP_NOTIFICATION` sentinel to cancel
    /// the creation of the notification (in the port: the
    /// [`SKIP_NOTIFICATION`] string).
    async fn _prepare_payload(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payload: Value = p.get("payload", null)?;
        p.done()?;
        Ok(Ret::Value(payload))
    }
}

method! {
    /// `_ensure_hooks()` (bus.py:118): install the precommit hook creating
    /// the `bus.bus` rows of the pending notifications.
    async fn _ensure_hooks(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let cr = recs.env().cr().clone();
        if cr.precommit.data_get("bus.bus.values").is_none() {
            cr.precommit.data_set("bus.bus.values", Value::Array(Vec::new()));
            let this = recs.clone();
            cr.precommit.add(move || Box::pin(create_bus_hook(this)));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_ensure_notify_hook(channels)` (bus.py:139).
    ///
    /// Notify the given channels once the rows are committed. Called from the
    /// precommit hook, so that a payload skipped at that point does not notify
    /// a channel that has nothing to fetch.
    async fn _ensure_notify_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channels: Value = p.get("channels", null)?;
        p.done()?;
        let cr = recs.env().cr().clone();
        match cr.postcommit.data_get("bus.bus.channels") {
            Some(Value::Array(existing)) => {
                // Python: `postcommit.data["bus.bus.channels"].update(channels)`
                let mut merged: Object = Object::new();
                for channel in existing.iter().chain(channels.as_slice().unwrap_or_default()) {
                    merged.insert(channel.py_repr(), channel.clone());
                }
                cr.postcommit.data_set("bus.bus.channels", Value::from_vec(merged.into_values().collect::<Vec<Value>>()));
            }
            _ => {
                // Python: `postcommit.data["bus.bus.channels"] = OrderedSet(channels)`
                let existing: Vec<Value> = channels.as_slice().unwrap_or_default().to_vec();
                cr.postcommit.data_set("bus.bus.channels", Value::from_vec(existing));
                let this = recs.clone();
                cr.postcommit.add(move || Box::pin(notify_hook(this)));
            }
        }
        Ok(Ret::None)
    }
}

/// `bus.tools.notifications.fetch_bus_notifications(cr, channels_by_last, ignore_ids)`
/// (notifications.py:33, unit bus-tls-notifications): the notifications of the
/// given channels, grouped by channel as a `{channel: [notification]}` dict.
async fn fetch_bus_notifications(
    _cr: &Cursor,
    _channels_by_last_fetched_id: &Value,
    _ignore_ids: Option<&[i64]>,
) -> OdooResult<Value> {
    todo!("TODO(port): bus.py:174 uses bus.tools.notifications.fetch_bus_notifications (unit bus-tls-notifications)")
}

method! {
    /// `_poll(channels, last=0, ignore_ids=None)` (bus.py:173).
    async fn _poll(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channels: Vec<Value> = p.get("channels", Vec::new())?;
        let last: Value = p.get("last", null)?;
        let ignore_ids: Option<Vec<i64>> = p.opt("ignore_ids")?;
        p.done()?;
        let mut channels_by_last: Object = Object::new();
        channels_by_last.insert(last.to_string(), Value::from_vec(channels));
        let notifications_by_channel = fetch_bus_notifications(
            recs.env().cr(),
            &Value::Object(channels_by_last),
            ignore_ids.as_deref(),
        )
        .await?;
        // Python: `sorted((notif for notifs in notifications_by_channel.values()
        //     for notif in notifs), key=lambda notif: notif["id"])`
        let mut notifications: Vec<Value> = Vec::new();
        let empty = Object::new();
        for group in notifications_by_channel.as_object().unwrap_or(&empty).values() {
            if let Some(items) = group.as_slice() {
                notifications.extend(items.iter().cloned());
            }
        }
        let id_of = |notif: &Value| notif.get("id").cloned().unwrap_or(null);
        notifications.sort_by(|a, b| id_of(a).py_cmp(&id_of(b)).unwrap_or(std::cmp::Ordering::Equal));
        Ok(Ret::Value(Value::from_vec(notifications)))
    }
}

method! {
    /// `_bus_last_id()` (bus.py:182).
    async fn _bus_last_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let last = recs.model("bus.bus").search(&v!([]), 0, Some(1), Some("id desc")).await?;
        Ok(Ret::Value(if last.is_empty() { v!(0) } else { last.id()?.to_value() }))
    }
}

// ---------------------------------------------------------------------------
// BusListenerMixin (bus_listener_mixin.py:6-25)
// ---------------------------------------------------------------------------

/// `class BusListenerMixin(models.AbstractModel)` (bus_listener_mixin.py:6).
///
/// Allow sending messages related to the current model via as a bus.bus
/// channel. The model needs to be allowed as a valid channel for the bus in
/// `_build_bus_channel_list`.
pub struct BusListenerMixin;

impl ModelDef for BusListenerMixin {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("bus.listener.mixin").description("Can send messages via bus.bus").abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_bus_send", _bus_send), Method::new("_bus_channels", _bus_channels)]
    }
}

method! {
    /// `_bus_send(notification_type, message, /, *, subchannel=None)`
    /// (bus_listener_mixin.py:15): send a notification to the webclient.
    async fn _bus_send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let notification_type: Value = p.get("notification_type", null)?;
        let message: Value = p.get("message", null)?;
        let subchannel: Value = p.get("subchannel", null)?;
        p.done()?;
        let channels = ret_value(
            recs.call("_bus_channels", &[], &Object::new()).await?,
            "bus.listener.mixin._bus_channels",
        )?;
        for main_channel in channels.as_slice().unwrap_or_default() {
            // Python: `assert isinstance(main_channel, models.Model)` and
            // `main_channel.ensure_one()` — a record channel crosses as
            // ("model_name", id), one entry per record.
            let Some(items) = main_channel.as_slice() else {
                return Err(OdooError::internal(
                    "a bus channel of _bus_channels() should be a record (\"model_name\", id)",
                ));
            };
            if items.len() != 2 || items[0].as_str().is_none() || items[1].as_i64().is_none() {
                return Err(OdooError::internal(
                    "a bus channel of _bus_channels() should be a record (\"model_name\", id)",
                ));
            }
            // _sendone: channel is safe (record or tuple with record)
            let channel = if subchannel.is_null() {
                main_channel.clone()
            } else {
                v!((items[0].clone(), items[1].clone(), subchannel.clone()))
            };
            recs.model("bus.bus")
                .call("_sendone", &[channel, notification_type.clone(), message.clone()], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_bus_channels()` (bus_listener_mixin.py:24): `return self` — each
    /// record of the recordset is a channel (crossing as ("model_name", id)
    /// tuples).
    async fn _bus_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let channels: Vec<Value> = recs
            .ids()
            .iter()
            .map(|id| v!((recs.model_name(), id.to_value())))
            .collect();
        Ok(Ret::Value(Value::from_vec(channels)))
    }
}

/// The classes of this unit file, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(BusBus),
        Arc::new(BusListenerMixin),
        Arc::new(extensions::IrAttachment),
        Arc::new(extensions::IrHttp),
        Arc::new(extensions::IrModel),
        Arc::new(extensions::IrQWeb),
        Arc::new(ir_websocket::IrWebsocket),
        Arc::new(res_extensions::ResGroups),
        Arc::new(res_extensions::ResPartner),
        Arc::new(res_extensions::ResUsers),
        Arc::new(res_extensions::ResUsersSettings),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `channel_with_db` (bus.py:41).
    #[test]
    fn channel_with_db_prefixes_channels() {
        // Python: `isinstance(channel, str)` — ("mydb", channel)
        assert!(channel_with_db("mydb", &v!("broadcast"))
            .py_eq(&v!(("mydb", "broadcast"))));
        // Python: `isinstance(channel, models.Model)` — a record channel is
        // ("model_name", id) → (dbname, model_name, id)
        assert!(channel_with_db("mydb", &v!(("res.users", 2)))
            .py_eq(&v!(("mydb", "res.users", 2))));
        // Python: `(channel[0], channel[1])` — ("model_name", id, subchannel)
        // → (dbname, model_name, id, subchannel)
        assert!(channel_with_db("mydb", &v!(("res.users", 2, "discuss.channel")))
            .py_eq(&v!(("mydb", "res.users", 2, "discuss.channel"))));
        // any other channel passes through unchanged
        let passthrough = v!(["not", "a", "record", "channel"]);
        assert!(channel_with_db("mydb", &passthrough).py_eq(&passthrough));
        // a tuple that is not a record channel (second item is not an id)
        let passthrough = v!(("res.users", "many"));
        assert!(channel_with_db("mydb", &passthrough).py_eq(&passthrough));
    }

    /// `get_notify_payload_max_length` (bus.py:21).
    #[test]
    fn notify_payload_max_length() {
        // no env var: the default
        // (the env var is read per call in the port, at import in Python)
        if env::var("ODOO_NOTIFY_PAYLOAD_MAX_LENGTH").is_ok() {
            env::remove_var("ODOO_NOTIFY_PAYLOAD_MAX_LENGTH");
        }
        assert_eq!(get_notify_payload_max_length(8000), 8000);
        // a garbage value warns and falls back on the default
        env::set_var("ODOO_NOTIFY_PAYLOAD_MAX_LENGTH", "not-a-number");
        assert_eq!(get_notify_payload_max_length(1234), 1234);
        // a valid value
        env::set_var("ODOO_NOTIFY_PAYLOAD_MAX_LENGTH", "1024");
        assert_eq!(get_notify_payload_max_length(8000), 1024);
        env::remove_var("ODOO_NOTIFY_PAYLOAD_MAX_LENGTH");
    }

    /// The `SKIP_NOTIFICATION` sentinel marker.
    #[test]
    fn skip_notification_marker() {
        assert_eq!(SKIP_NOTIFICATION, "__bus_skip_notification__");
        assert!(Value::from(SKIP_NOTIFICATION).as_str() == Some(SKIP_NOTIFICATION));
    }

    /// The classes of the unit, in the order of the Python files.
    #[test]
    fn defs_lists_every_class_in_file_order() {
        let names: Vec<Option<String>> = defs().iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                // bus.py
                Some("bus.bus".into()),
                // bus_listener_mixin.py
                Some("bus.listener.mixin".into()),
                // ir_attachment.py (_name = _inherit = [...])
                Some("ir.attachment".into()),
                // ir_http.py (pure extension)
                None,
                // ir_model.py (pure extension)
                None,
                // ir_qweb.py (pure extension)
                None,
                // ir_websocket.py
                Some("ir.websocket".into()),
                // res_groups.py (_name = _inherit = [...])
                Some("res.groups".into()),
                // res_partner.py (pure extension)
                None,
                // res_users.py (pure extension)
                None,
                // res_users_settings.py (pure extension)
                None,
            ]
        );
    }

    /// The fields of `bus.bus`, in the order of the Python class.
    #[tokio::test]
    async fn bus_bus_fields() {
        let mut registry = odoo_orm::registry::Registry::init("bus_fields_test", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new("bus.bus", BusBus.meta());
        for field in BusBus.fields() {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("bus.bus", &name);
            class.fields.insert(name, field);
        }
        registry.models.insert("bus.bus".into(), Arc::new(class));
        let registry = Arc::new(registry);
        let env = odoo_orm::environments::Environment::detached(Arc::clone(&registry));
        let bus = env.model("bus.bus");
        let names: Vec<String> = bus.class().fields.keys().cloned().collect();
        assert_eq!(names, vec!["channel", "message", "create_date"]);
        let class = bus.class();
        assert_eq!(class.get_field("channel").unwrap().string.as_deref(), Some("Channel"));
        assert_eq!(class.get_field("message").unwrap().string.as_deref(), Some("Message"));
        assert!(class.get_field("create_date").unwrap().index.is_some());
    }
}
