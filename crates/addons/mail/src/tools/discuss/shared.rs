//! Shared plumbing of the `discuss.py` port: the `Value`-boundary helpers
//! used by the dynamic calls (recordsets returned by a model method cross as
//! ids — contract §13/§14) and the module-level `ids_by_model` table of the
//! Python file.

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

/// `ids_by_model` (discuss.py:167): the identifying fields of each store
/// model, `("id",)` by default. `DiscussApp`, `Rtc` and `Store` are
/// singletons (the empty tuple), `mail.thread` identifies by
/// `("model", "id")`.
pub fn ids_by_model(model_name: &str) -> &'static [&'static str] {
    match model_name {
        "DiscussApp" | "Rtc" | "Store" => &[],
        "mail.thread" => &["model", "id"],
        _ => &["id"],
    }
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(super) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a dynamic-call result stands for: `Ret::Records` as itself,
/// an id or a list of ids browsed on ``model``, anything falsy as an empty
/// recordset (Python reads falsy results as the empty recordset).
pub(super) fn ret_to_recs(ret: Ret, env: &Environment, model: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::Value(value) => Ok(env.model(model).browse(ids_of_value(&value)?)),
        Ret::None => Ok(env.model(model).browse(())),
    }
}

/// The Python `==` of recordsets: same model, same ids as *sets* (the port's
/// `PartialEq` is stricter — same environment and the same order).
pub(super) fn recs_eq(a: &Records, b: &Records) -> bool {
    use std::collections::HashSet;
    a.model_name() == b.model_name()
        && a.ids().iter().collect::<HashSet<_>>() == b.ids().iter().collect::<HashSet<_>>()
}

/// The record ids a `Value` stands for (an id, a list of ids, or anything
/// falsy for none).
pub(super) fn ids_of_value(value: &Value) -> OdooResult<Vec<Id>> {
    let mut ids = Vec::new();
    match value {
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            for item in items.as_slice().unwrap_or(&[]) {
                ids.push(Id::from_value(item)?);
            }
        }
        value if value.is_truthy() => ids.push(Id::from_value(value)?),
        _ => {}
    }
    Ok(ids)
}

/// The ids of a recordset as the `Value` a dynamic call or a context carries
/// (an empty recordset gives `False`, like a falsy Python recordset).
pub(super) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(id.to_value());
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The key a record id takes in a JSON object (`written_fields_by_record`):
/// Python dict keys are ids, which JSON serializes as strings.
pub(super) fn id_key(id: &Id) -> String {
    match id {
        Id::Db(id) => id.to_string(),
        Id::New(new_id) => new_id.py_str(),
    }
}

/// The bool a `get_bool` dynamic call returned.
pub(super) async fn param_bool(params: &Records, key: &str) -> OdooResult<bool> {
    let ret = params.call("get_bool", &[Value::from(key)], &Object::new()).await?;
    Ok(ret_value(ret, "get_bool")?.is_truthy())
}

/// The string a `get_str` dynamic call returned (`""` for `None`, like the
/// empty string Python callers treat as missing).
pub(super) async fn param_str(params: &Records, key: &str) -> OdooResult<String> {
    let ret = params.call("get_str", &[Value::from(key)], &Object::new()).await?;
    let value = ret_value(ret, "get_str")?;
    Ok(value.as_str().unwrap_or_default().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ids_by_model`: the table of the Python module.
    #[test]
    fn test_ids_by_model() {
        assert_eq!(ids_by_model("DiscussApp"), &[] as &[&str]);
        assert_eq!(ids_by_model("Rtc"), &[] as &[&str]);
        assert_eq!(ids_by_model("Store"), &[] as &[&str]);
        assert_eq!(ids_by_model("mail.thread"), &["model", "id"]);
        assert_eq!(ids_by_model("discuss.channel"), &["id"]);
        assert_eq!(ids_by_model("anything.else"), &["id"]);
    }

    /// `ret_to_recs`: recordsets pass through, ids are browsed, falsy values
    /// give the empty recordset.
    #[test]
    fn test_ret_to_recs() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_recs", Vec::new());
        let class = odoo_orm::model_class::ModelClass::new(
            "mail.guest",
            odoo_orm::model_class::ModelMeta::new("mail.guest"),
        );
        registry.set_model("mail.guest", std::sync::Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(std::sync::Arc::new(registry));
        let empty = env.model("mail.guest");
        assert_eq!(ret_to_recs(Ret::Records(empty.clone()), &env, "mail.guest").unwrap(), empty);
        assert_eq!(ret_to_recs(Ret::None, &env, "mail.guest").unwrap(), empty);
        let browsed = ret_to_recs(Ret::Value(v!(7)), &env, "mail.guest").unwrap();
        assert_eq!(browsed.ids(), &[Id::Db(7)]);
        let browsed = ret_to_recs(Ret::Value(v!([7, 9])), &env, "mail.guest").unwrap();
        assert_eq!(browsed.ids(), &[Id::Db(7), Id::Db(9)]);
        assert_eq!(ret_to_recs(Ret::Value(v!(false)), &env, "mail.guest").unwrap(), empty);
    }

    /// `id_key`: database ids are their decimal form, new ids their Python
    /// string form (the JSON object keys).
    #[test]
    fn test_id_key() {
        assert_eq!(id_key(&Id::Db(5)), "5");
        let new_id = Id::New(odoo_orm::identifiers::NewId::with_origin(7));
        assert_eq!(id_key(&new_id), "NewId_7");
    }
}

/// The mock models the discuss tests run on: a `discuss.channel` class with
/// the fields and the bus hooks, and a `mail.guest` whose guest lookup finds
/// nothing.
#[cfg(test)]
pub(crate) mod test_fixture {
    use std::cell::RefCell;
    use std::sync::Arc;

    use odoo::prelude::*;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::method::{BoxedMethod, Method, MethodCtx, Ret};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    thread_local! {
        /// The `_bus_send` calls the current test captured
        /// (`[type, payload, subchannel]`) — thread-local, so the parallel
        /// tests of the binary never see each other's payloads.
        static BUS_SENT: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
    }

    /// The `_bus_send` calls of this test, most recent last.
    pub fn bus_sent() -> Vec<Value> {
        BUS_SENT.with(|bus| bus.borrow().clone())
    }

    /// Forget the captured sends.
    pub fn bus_sent_clear() {
        BUS_SENT.with(|bus| bus.borrow_mut().clear());
    }

    pub fn bus_send_mock<'a>(
        _recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        let type_ = args.first().cloned().unwrap_or(Value::Null);
        let payload = args.get(1).cloned().unwrap_or(Value::Null);
        let subchannel = kwargs.get("subchannel").cloned().unwrap_or(Value::Null);
        Box::pin(async move {
            BUS_SENT.with(|bus| bus.borrow_mut().push(v!([type_, payload, subchannel])));
            Ok(Ret::None)
        })
    }

    pub fn bus_channels_mock<'a>(
        recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        // the bus channels of the record: the recordset itself
        let recs = recs.clone();
        Box::pin(async move { Ok(Ret::Records(recs)) })
    }

    /// The null-cursor environment on a registry with the mock models.
    pub fn fixture(db: &str) -> Environment {
        let mut registry = Registry::init(db, Vec::new());
        let mut channel = ModelClass::new("discuss.channel", ModelMeta::new("discuss.channel"));
        channel.fields.insert("id".into(), FieldDef::id());
        channel.fields.insert("name".into(), FieldDef::char("name"));
        channel.fields.insert("channel_type".into(), FieldDef::char("channel_type"));
        channel.fields.insert("model".into(), FieldDef::char("model"));
        channel.fields.insert("res_id".into(), FieldDef::integer("res_id"));
        // a no-op _store_*_fields method, for the _get_fields_method probes
        channel.methods.insert(
            "_store_x_fields".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_store_x_fields",
                |_recs, _args, _kwargs, _cx| Box::pin(async { Ok(Ret::None) }),
            )])),
        );
        channel.methods.insert(
            "_bus_send".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_bus_send", bus_send_mock)])),
        );
        channel.methods.insert(
            "_bus_channels".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_bus_channels", bus_channels_mock)])),
        );
        registry.set_model("discuss.channel", Arc::new(channel));
        let mut guest = ModelClass::new("mail.guest", ModelMeta::new("mail.guest"));
        guest.fields.insert("id".into(), FieldDef::id());
        guest.methods.insert(
            "_get_guest_from_token".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_get_guest_from_token",
                |_recs, _args, _kwargs, _cx| Box::pin(async { Ok(Ret::None) }),
            )])),
        );
        registry.set_model("mail.guest", Arc::new(guest));
        Environment::null_cursor(Arc::new(registry))
    }

    /// A browsed channel record (a real id, no database read involved).
    pub fn channel(env: &Environment, id: i64) -> Records {
        env.model("discuss.channel").browse(id)
    }

    /// A new `discuss.channel` record with cached values (no database read).
    pub async fn new_channel(env: &Environment, vals: Object) -> OdooResult<Records> {
        env.model("discuss.channel").new_record(vals, None, None).await
    }
}
