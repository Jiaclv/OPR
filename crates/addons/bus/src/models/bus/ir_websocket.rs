//! Port of `odoo/addons/bus/models/ir_websocket.py` (108) — the
//! `ir.websocket` model the websocket server dispatches to (submodule of
//! `bus.rs`, unit bus-mdl-bus). The websocket server side itself (`wsrequest`,
//! `WebsocketConnectionHandler`) is the unit bus-tls-websocket and the
//! dispatcher (`bus.bus_dispatcher`) is the unit bus-tls-bus_dispatcher: the
//! seams stay `todo!()`.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{channel_with_db, ret_value};

/// `_logger = logging.getLogger(__name__)`
/// (`odoo.addons.bus.models.ir_websocket`).
fn logger() -> odoo::netsvc::Logger {
    odoo::netsvc::Logger::new("odoo.addons.bus.models.ir_websocket")
}

/// `wsrequest.ws.send_worker_internal_message(...)` (bus/websocket.py, unit
/// bus-tls-websocket): send an internal message to the websocket worker.
async fn send_worker_internal_message(_recs: &Records, _message: &str, _payload: &Value) -> OdooResult<()> {
    todo!("TODO(port): ir_websocket.py:91 uses bus.websocket.wsrequest.ws.send_worker_internal_message (unit bus-tls-websocket)")
}

/// `bus.bus_dispatcher.dispatch.subscribe(channels, last, ws)` (bus_dispatcher.py,
/// unit bus-tls-bus_dispatcher).
async fn dispatch_subscribe(_data: &Object) -> OdooResult<()> {
    todo!("TODO(port): ir_websocket.py:96 uses bus.bus_dispatcher.dispatch.subscribe (unit bus-tls-bus_dispatcher)")
}

/// `class IrWebsocket(models.AbstractModel)` (ir_websocket.py:17).
pub struct IrWebsocket;

impl ModelDef for IrWebsocket {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.websocket").description("websocket message handling").abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_build_bus_channel_list", _build_bus_channel_list),
            Method::new("_serve_ir_websocket", _serve_ir_websocket),
            Method::new("_prepare_subscribe_data", _prepare_subscribe_data),
            Method::new("_subscribe", _subscribe),
            Method::new("_on_websocket_closed", _on_websocket_closed),
            // @classmethod — called by the websocket layer through the model
            // registry, so it is registered like any other method (`recs`
            // stands for `cls`).
            Method::new("_authenticate", _authenticate),
        ]
    }
}

method! {
    /// `_build_bus_channel_list(channels)` (ir_websocket.py:21).
    ///
    /// Return the list of channels to subscribe to. Override this
    /// method to add channels in addition to the ones the client
    /// sent.
    ///
    /// :param channels: The channel list sent by the client.
    async fn _build_bus_channel_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channels: Vec<Value> = p.get("channels", Vec::new())?;
        p.done()?;
        // Python: `req = request or wsrequest` — without an http request the
        // websocket request object of the websocket server is used.
        let request = odoo_http::root::request_opt();
        if request.is_none() {
            todo!("TODO(port): ir_websocket.py:29 uses bus.websocket.wsrequest (unit bus-tls-websocket)")
        }
        let mut channels = channels;
        channels.push(v!("broadcast"));
        channels.extend(recs.env().user().recs("all_group_ids").await?.ids().iter().map(|group| {
            v!(("res.groups", group.to_value()))
        }));
        if request.as_ref().map(|req| req.session().uid().is_truthy()).unwrap_or(false) {
            channels.push(v!(("res.partner", recs.env().user().recs("partner_id").await?.id()?.to_value())));
            channels.push(v!(("res.users", recs.env().user().id()?.to_value())));
        }
        Ok(Ret::Value(Value::from_vec(channels)))
    }
}

method! {
    /// `_serve_ir_websocket(event_name, data)` (ir_websocket.py:37).
    ///
    /// Process websocket events. Modules can override this method to handle
    /// their own events. But overriding this method is not recommended and
    /// should be carefully considered, because at the time of writing this
    /// message, Odoo.sh does not use this method. Each new event should have a
    /// corresponding http route and Odoo.sh infrastructure should be updated
    /// to reflect it. On top of that, the event processing is very time,
    /// ressource and error sensitive.
    async fn _serve_ir_websocket(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let event_name: Value = p.get("event_name", null)?;
        let data: Value = p.get("data", null)?;
        p.done()?;
        let _ = (event_name, data);
        Ok(Ret::None)
    }
}

method! {
    /// `_prepare_subscribe_data(channels, last)` (ir_websocket.py:45).
    ///
    /// Parse the data sent by the client and return the list of channels
    /// and the last known notification id. This will be used both by the
    /// websocket controller and the websocket request class when the
    /// `subscribe` event is received.
    ///
    /// :param typing.List[str] channels: List of channels to subscribe to sent
    ///     by the client.
    /// :param int last: Last known notification sent by the client.
    ///
    /// :return:
    ///     A dict containing the following keys:
    ///     - channels (set of str): The list of channels to subscribe to.
    ///     - last (int): The last known notification id.
    ///
    /// :raise ValueError: If the list of channels is not a list of strings.
    async fn _prepare_subscribe_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channels: Vec<Value> = p.get("channels", Vec::new())?;
        let last: Value = p.get("last", null)?;
        p.done()?;
        if !channels.iter().all(|channel| channel.as_str().is_some()) {
            return Err(OdooError::internal("bus.Bus only string channels are allowed."));
        }
        // sudo - bus.bus: reading non-sensitive last bus id.
        let bus_last_id = ret_value(
            recs.model("bus.bus").sudo(true).call("_bus_last_id", &[], &Object::new()).await?,
            "bus.bus._bus_last_id",
        )?
        .to_i64()
        .unwrap_or(0);
        // Python: `if not isinstance(last, int) or isinstance(last, bool)` —
        // the port's `Value::as_i64` only matches `Value::Int` (bools excluded).
        let last = match last.as_i64() {
            None => {
                logger().warning(
                    "Missing or invalid last_id provided on subscribe: notifications created between \
                     the data fetch and the first subscription may be missed. Pass the `last_id` \
                     of the time the data was collected to avoid this gap. See `_get_bus_session_info`",
                );
                bus_last_id
            }
            Some(last) if last > bus_last_id => bus_last_id,
            Some(last) => last,
        };
        // Python: `OrderedSet(channel_with_db(dbname, c) for c in
        //     self._build_bus_channel_list(list(channels)))` — insertion-ordered
        // and deduplicated, like the Python `OrderedSet`.
        let dbname = recs.env().cr().dbname().to_string();
        let client_channels = ret_value(
            recs.call("_build_bus_channel_list", &[Value::from_vec(channels)], &Object::new()).await?,
            "ir.websocket._build_bus_channel_list",
        )?;
        // the Python `OrderedSet` — an insertion-ordered set: an `Object`
        // (an `IndexMap<String, Value>`) keyed by the repr of the channel
        let mut channel_set: Object = Object::new();
        for channel in client_channels.as_slice().unwrap_or_default() {
            let channel = channel_with_db(&dbname, channel);
            channel_set.insert(channel.py_repr(), channel);
        }
        Ok(Ret::Value(v!({
            "channels": Value::from_vec(channel_set.into_values().collect::<Vec<Value>>()),
            "last": last,
        })))
    }
}

method! {
    /// `_subscribe(og_data)` (ir_websocket.py:85).
    async fn _subscribe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let og_data: Object = p.get("og_data", Object::new())?;
        p.done()?;
        let data = ret_value(
            recs.call(
                "_prepare_subscribe_data",
                &[og_data.req("channels").cloned().unwrap_or(null), og_data.req("last").cloned().unwrap_or(null)],
                &Object::new(),
            )
            .await?,
            "ir.websocket._prepare_subscribe_data",
        )?;
        let data = match data {
            Value::Object(data) => data,
            _ => return Err(OdooError::internal("_prepare_subscribe_data did not return a dict")),
        };
        // sudo - bus.bus: checking if last received notification still exists is acceptable.
        let check_outdated = og_data.get("check_outdated").map(Value::is_truthy).unwrap_or(false);
        if check_outdated {
            let last = og_data.get("last").cloned().unwrap_or(null);
            let found = recs
                .model("bus.bus")
                .sudo(true)
                .search(&v!([v!(["id", "=", last])]), 0, None, None)
                .await?;
            if found.is_empty() {
                send_worker_internal_message(recs, "bus/subscription_outdated", &null).await?;
            }
        }
        if og_data.get("last") != data.get("last") {
            // Last was outdated, ask the worker to update its local state to the last
            // known server id.
            let last = data.get("last").cloned().unwrap_or(null);
            send_worker_internal_message(recs, "bus/last_id_reset", &last).await?;
        }
        dispatch_subscribe(&data).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_on_websocket_closed(cookies)` (ir_websocket.py:98).
    ///
    /// Function invoked upon WebSocket termination. Modules can override this
    /// method to add custom behavior.
    async fn _on_websocket_closed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let cookies: Value = p.get("cookies", null)?;
        p.done()?;
        let _ = cookies;
        Ok(Ret::None)
    }
}

method! {
    /// `_authenticate()` (ir_websocket.py:103, a `@classmethod` — the
    /// websocket layer calls it through the registry; `recs` stands for
    /// `cls`).
    async fn _authenticate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        todo!("TODO(port): ir_websocket.py:104 uses bus.websocket.wsrequest (session, env, update_env) (unit bus-tls-websocket)")
    }
}
