//! Shared plumbing of the `mail_thread.py:186-1576` port (unit
//! mail-mdl-mail_thread_2): the `Value`-boundary shape conversions used by the
//! dynamic calls (contract §13), and the `Route` type of the mail gateway.

use odoo::prelude::*;
use odoo_orm::prelude::*;

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// `self.ids` as the list of int `Value`s an SQL parameter or a domain leaf
/// carries.
pub(super) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The record ids a dynamic-call value stands for (an int, a list of ints or a
/// falsy value), as database ids.
pub(super) fn db_ids_of_value(value: &Value) -> Vec<i64> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(*id),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(Value::as_i64));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(super) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The `Value` a dynamic call returned, when it must carry one.
pub(super) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// `self.env.cr.precommit.data` (the aggregation dict of the precommit
/// callbacks, tools/misc.py `Callbacks.data`): the port's
/// `odoo::sql_db::Callbacks` has no `data` dict yet, so every reader or writer
/// of it is an honest gap until the integrator adds one.
pub(super) fn precommit_data() -> OdooResult<Value> {
    todo!("TODO(port): mail_thread.py uses cr.precommit.data, which the port's odoo::sql_db::Callbacks does not have yet (add a data dict to Callbacks)")
}

/// The dict key an id carries (`Object` keys are strings; Python keys these
/// dicts by record id).
pub(super) fn id_key(id: &Id) -> OdooResult<String> {
    Ok(db_id(id)?.to_string())
}

/// The message headers the routing bodies read on the raw email: the
/// `Return-Path`, `subject` and `To` of `decode_message_header` /
/// `message.get(...)` calls.
#[derive(Clone, Debug, Default)]
pub(super) struct MessageHeaders {
    /// `decode_message_header(message, 'Return-Path')`
    pub return_path: String,
    /// `message.get('subject')`
    pub subject: String,
    /// `message['To']`
    pub to: String,
}

/// The headers of the raw message (`Value::Binary`, the RFC 2822 bytes the
/// message crosses the `Value` boundary as — the convention of the ported
/// `ir.mail_server`). Decoding them needs the `mail-parser` crate (through
/// `odoo_tools::mail::decode_message_header`), which is not in this unit's
/// dependency list yet.
pub(super) fn message_headers_of(message: &Value) -> OdooResult<MessageHeaders> {
    let _ = message;
    todo!("TODO(port): mail_thread.py:808-824 reads the Return-Path/subject/To headers of the raw message; needs the mail-parser crate (odoo_tools::mail::decode_message_header) in this unit's dependency list")
}

/// `message.get_content_type()` (mail_thread.py:1036): the MIME content type
/// of the raw message. Same dependency gap as [`message_headers_of`].
pub(super) fn message_content_type_of(message: &Value) -> OdooResult<String> {
    let _ = message;
    todo!("TODO(port): mail_thread.py:1036 calls message.get_content_type() on the raw message; needs the mail-parser crate in this unit's dependency list")
}

/// `isinstance(record, self.pool['mail.thread'])`: whether the record's
/// composed class inherits `mail.thread`. The registry has no ancestry test
/// yet, so the membership of a mail.thread-only method (`_message_auto_subscribe`)
/// in the class stands in for it (a model overriding that method without
/// inheriting the mixin does not exist in the addons).
pub(super) fn extends_mail_thread(recs: &Records) -> bool {
    recs.class().method_chain("_message_auto_subscribe").is_some()
}

/// `hasattr(recordset, method)`: the class knows the method.
pub(super) fn has_method(recs: &Records, method: &str) -> bool {
    recs.class().method_chain(method).is_some()
}

/// One route of the mail gateway: the `(model, thread_id, custom_values,
/// user_id, alias)` tuple of `message_route` (mail_thread.py:1192). The alias
/// recordset travels as its id through the `Value` boundary, like every
/// recordset inside a dict (contract §14).
#[derive(Clone, Debug)]
pub(super) struct Route {
    /// the target model
    pub model: String,
    /// the thread to update (`None`/`0`/`False`: create a new record)
    pub thread_id: Option<i64>,
    /// the custom values for `message_new`
    pub custom_values: Option<Object>,
    /// the user the mail is processed for
    pub user_id: Option<i64>,
    /// the matched `mail.alias` record, by id (`None`: no alias)
    pub alias_id: Option<i64>,
}

impl Route {
    /// The 5-tuple as the `Value` the registered methods carry.
    pub fn to_value(&self) -> Value {
        Value::from_vec([
            Value::from(self.model.as_str()),
            match self.thread_id {
                Some(id) => Value::Int(id),
                None => Value::Bool(false),
            },
            match &self.custom_values {
                Some(values) => Value::Object(values.clone()),
                None => Value::Null,
            },
            match self.user_id {
                Some(id) => Value::Int(id),
                None => Value::Bool(false),
            },
            match self.alias_id {
                Some(id) => Value::Int(id),
                None => Value::Bool(false),
            },
        ])
    }

    /// Parse the 5-tuple a `Value` carries (a list or a tuple).
    pub fn of_value(value: &Value) -> OdooResult<Route> {
        let items = value
            .as_slice()
            .ok_or_else(|| OdooError::internal("a route should be a list or a tuple"))?;
        if items.len() != 5 {
            return Err(OdooError::internal(
                "a route should contain 5 elements: model, thread_id, custom_values, uid, alias record",
            ));
        }
        let model = items[0].to_string();
        let thread_id = items[1].as_i64().filter(|id| *id != 0);
        let custom_values = match &items[2] {
            Value::Object(values) => Some(values.clone()),
            Value::Null | Value::Bool(false) => None,
            other => {
                return Err(OdooError::internal(format!(
                    "route custom_values should be a dict, got {}",
                    other.py_repr()
                )))
            }
        };
        let user_id = items[3].as_i64().filter(|id| *id != 0);
        let alias_id = items[4].as_i64().filter(|id| *id != 0);
        Ok(Route { model, thread_id, custom_values, user_id, alias_id })
    }
}

/// The list of routes a `Value` carries.
pub(super) fn routes_of_value(value: &Value) -> OdooResult<Vec<Route>> {
    let mut routes = Vec::new();
    if let Some(items) = value.as_slice() {
        for item in items {
            routes.push(Route::of_value(item)?);
        }
    }
    Ok(routes)
}

/// The list of routes as the `Value` a registered method returns.
pub(super) fn routes_to_value(routes: &[Route]) -> Value {
    Value::from_vec(routes.iter().map(Route::to_value).collect::<Vec<_>>())
}

/// What `_routing_check_route` answers: the checked route, Python's falsy
/// empty tuple `()` (fall through to the other route candidates) or `False`
/// (the alias bounced the mail: stop the routing).
#[derive(Clone, Debug)]
pub(super) enum RouteCheck {
    /// the checked route tuple
    Route(Route),
    /// `()` — falsy but not `False`
    Skipped,
    /// `False` — the mail was bounced
    Invalid,
}
