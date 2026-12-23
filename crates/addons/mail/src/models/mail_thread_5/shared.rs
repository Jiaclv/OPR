//! Shared plumbing of the `mail_thread.py:4521-5487` port (unit
//! mail-mdl-mail_thread_5): the `Value`-boundary shape conversions used by
//! the dynamic calls (contract §13), the sorted `url_encode` of werkzeug and
//! the local `SHARE_DOMAIN` builder.

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::prelude::*;

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64().ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The ids of a recordset as a plain list `Value` (an empty recordset gives
/// `[]`, like Python's `record.ids` — unlike [`rec_ids_value`]).
pub(super) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.ids().iter().filter_map(|id| id.as_i64()).map(Value::Int).collect())
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value), as database ids.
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

/// The `(model, ids)` pair a `[model_name, [ids...]]` value carries; a value
/// without a model reads as `None` and the ids of the bare form (the
/// convention of the ported gateway units for the recordset arguments whose
/// model the receiver cannot know — see `message_change_thread`).
pub(super) fn model_and_ids_of_value(value: &Value) -> (Option<String>, Vec<Id>) {
    if let Some(items) = value.as_slice() {
        if items.len() == 2 {
            if let Some(model) = items[0].as_str() {
                let ids: Vec<Id> = items[1]
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|id_| id_.as_i64().map(Id::Db))
                    .collect();
                return (Some(model.to_string()), ids);
            }
        }
    }
    (None, db_ids_of_value(value).into_iter().map(Id::Db).collect())
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(super) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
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

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(super) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// `value or alt`: the Python `or` on two dynamic values (the falsy forms of
/// ``value`` fall back on ``alt``).
pub(super) fn or_value(value: &Value, alt: Value) -> Value {
    if value.is_truthy() {
        value.clone()
    } else {
        alt
    }
}

/// `value in collection`: whether a dynamic value equals one of the items
/// (`py_eq`, so `True == 1`).
pub(super) fn value_in(items: &[Value], value: &Value) -> bool {
    items.iter().any(|item| item.py_eq(value))
}

/// `a_set.add(value)` on the ordered stand-ins the port keeps for Python
/// sets: push only when not already in the list.
pub(super) fn push_unique<T: PartialEq>(items: &mut Vec<T>, value: T) {
    if !items.contains(&value) {
        items.push(value);
    }
}

/// Python recordset equality (`a == b` on recordsets of different envs is
/// always false): same model, same env and same ids.
pub(super) fn py_records_eq(a: &Records, b: &Records) -> bool {
    a.model_name() == b.model_name() && a.env().ptr_eq(b.env()) && a.ids() == b.ids()
}

/// The `mail.message` record a dynamic-call argument stands for (the message
/// travels as its id, contract §13; falsy values give the empty recordset).
pub(super) fn message_of(recs: &Records, value: &Value) -> Records {
    let ids = db_ids_of_value(value).into_iter().map(Id::Db).collect::<Vec<_>>();
    recs.env().model("mail.message").browse(ids)
}

/// `SHARE_DOMAIN` (mail_message.py:33): non-tracking, non-internal messages
/// with a non-internal subtype — what public/portal users may see. The
/// defining unit is mail-mdl-mail_message (`mail_message::share_domain`);
/// the unit crate only compiles this file, so the same builder lives here
/// until the units merge (see the status file, For the integrator).
pub(super) fn share_domain() -> Domain {
    Domain::condition("message_type", "!=", CondValue::from_value("tracking"))
        .and_(Domain::condition("is_internal", "=", CondValue::from_value(false)))
        .and_(Domain::condition("subtype_id.internal", "=", CondValue::from_value(false)))
}

/// The legacy domain value a search method carries: the shape
/// `Domain::iter_legacy()` produces (`search`/`search_fetch` take a `Value`).
pub(super) fn domain_value(domain: &Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `werkzeug.urls.url_encode(params, sort=True)`: `key=value` pairs joined
/// with `&`, sorted by key, values `quote_plus`-encoded (letters, digits and
/// `_.-*~` safe, spaces as `+`) — the same port convention as the QR-code
/// hooks of the account addon.
pub(super) fn url_encode_sorted(params: &Object) -> String {
    let mut pairs: Vec<(&String, &Value)> = params.iter().collect();
    pairs.sort_by(|(a, _), (b, _)| a.as_str().cmp(b.as_str()));
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", quote_plus(key), quote_plus(&value.to_string())))
        .collect::<Vec<_>>()
        .join("&")
}

/// `urllib.parse.quote_plus`: percent-encode everything but the safe bytes,
/// spaces as `+`.
pub(super) fn quote_plus(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'*' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}
