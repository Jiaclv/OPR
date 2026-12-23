//! Shared plumbing of the `mail_thread.py:3043-4519` port (unit
//! mail-mdl-mail_thread_4): the `Value`-boundary shape conversions used by the
//! dynamic calls (contract §13), following the conventions of the
//! mail-mdl-mail_thread_2 unit — recordsets cross as ids, the recordsets
//! Python keeps inside dicts travel as `(model_name, [ids])` tuples, and the
//! registry-class checks go through the method-chain members.

use odoo::prelude::*;
use odoo_orm::prelude::*;

// `_logger = logging.getLogger(__name__)` (mail_thread.py:67) — the `log`
// target of this unit's macros is the literal
// "odoo.addons.mail.models.mail_thread" (log! wants string literals).

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The database ids a dynamic-call value stands for (an int, a list of ints or
/// a falsy value).
pub(crate) fn db_ids_of_value(value: &Value) -> Vec<i64> {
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

/// The record ids as the `Value` a dynamic call carries (an empty recordset
/// gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// A recordset as the `(model_name, [ids])` tuple the dynamic calls carry
/// (empty → `False`) — the encoding of `_get_recipient_data(records, ...)`
/// (see the mail_followers unit) and of the recordsets Python keeps inside
/// `render_values` (`message`, `record`, `company`, ...).
pub(crate) fn recs_value(recs: &Records) -> OdooResult<Value> {
    if recs.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Tuple(vec![
        Value::from(recs.model_name()),
        rec_ids_value(recs)?,
    ]))
}

/// Decode a `(model_name, [ids])` tuple value into its model name and ids
/// (`None` for `False` — Python's empty recordset); the encoding of the
/// recordsets the dynamic calls carry (see [`recs_value`]).
pub(crate) fn recs_parts_of_value(value: &Value) -> OdooResult<Option<(String, Vec<i64>)>> {
    let Some(items) = value.as_slice() else {
        return Ok(None);
    };
    if items.len() != 2 {
        return Err(OdooError::internal(
            "a recordset value should be a (model_name, ids) tuple or False",
        ));
    }
    let Some(model) = items[0].as_str() else {
        return Err(OdooError::internal(
            "a recordset value should name its model first",
        ));
    };
    Ok(Some((model.to_string(), db_ids_of_value(&items[1]))))
}

/// The `mail.message` recordset a `message` parameter carries — the notify
/// chain passes the message as its ids (the convention of the mail_thread_2
/// unit's `message_dict`).
pub(crate) fn message_of_value(recs: &Records, value: &Value) -> Records {
    let ids: Vec<Id> = db_ids_of_value(value).into_iter().map(Id::Db).collect();
    recs.env().model("mail.message").browse(ids)
}

/// The dict key of Python's `self.id if self else 0` on a result keyed by
/// res_id (the port keys the objects by the decimal id strings, the no-record
/// key being `"0"`).
pub(crate) fn self_key(recs: &Records) -> OdooResult<String> {
    if recs.is_empty() {
        return Ok("0".to_string());
    }
    Ok(db_id(&recs.id()?)?.to_string())
}

/// The entry a Python `dict[False]` read takes on a ported dict keyed by
/// res_id or `False` (the no-record reply-to of `_notify_get_reply_to`): the
/// `false` key, with the `0` key accepted as the fallback encoding.
pub(crate) fn falsy_key_value(object: &Object) -> Option<Value> {
    object
        .get("false")
        .or_else(|| object.get("0"))
        .cloned()
        .filter(|value| !value.is_null())
}

/// The `Value` a dynamic call returned, when it must carry one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a dynamic call returned.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        _ => Err(OdooError::internal(format!("{what} did not return records"))),
    }
}

/// Python `record.id`: the id `Value` of a singleton, `None` (`Value::Null`)
/// for an empty recordset.
pub(crate) fn id_value(recs: &Records) -> OdooResult<Value> {
    if recs.is_empty() {
        return Ok(Value::Null);
    }
    Ok(Value::Int(db_id(&recs.id()?)?))
}

/// The entry a Python `dict[key]` read takes for an id key, or Python's
/// default when the key is missing.
pub(crate) fn dict_get(object: &Value, key: &str, default: Value) -> OdooResult<Value> {
    if !object.is_truthy() {
        return Ok(default);
    }
    let object = Object::from_value(object)?;
    Ok(object.get(key).cloned().unwrap_or(default))
}

/// `str.splitlines()`: the Python line boundaries (\n, \r\n, \r, \v, \f,
/// \x1c, \x1d, \x1e, \x85, U+2028, U+2029). A trailing boundary produces no
/// empty last line, like Python.
pub(crate) fn splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        let is_boundary = matches!(
            ch,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}'
                | '\u{2028}' | '\u{2029}'
        );
        if is_boundary {
            lines.push(&text[start..idx]);
            if ch == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
                // \r\n is one boundary
                chars.next();
                start = idx + 2;
            } else {
                start = idx + ch.len_utf8();
            }
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// `json.dumps(value)`: the JSON text of a `Value` (the separators differ by
/// the spaces Python keeps — cosmetic only, `json.loads` is whitespace
/// agnostic).
pub(crate) fn json_dumps(value: &Value) -> String {
    serde_json::to_string(&value.to_json()).unwrap_or_else(|_| "null".to_string())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_splitlines_python_boundaries() {
        assert_eq!(splitlines("a\nb\rc\r\nd"), vec!["a", "b", "c", "d"]);
        assert_eq!(splitlines("a\n"), vec!["a"]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("plain"), vec!["plain"]);
        // the exotic boundaries of Python (\v, \f, \x85, U+2028)
        assert_eq!(
            splitlines("a\u{b}b\u{c}c\u{85}d\u{2028}e\u{2029}f"),
            vec!["a", "b", "c", "d", "e", "f"]
        );
    }

    #[test]
    fn test_value_shapes_of_the_boundary() {
        // rec_ids_value: an empty recordset cannot happen here without a
        // registry, so only the value shapes of the helpers are pinned
        assert_eq!(db_ids_of_value(&v!(3)), vec![3]);
        assert_eq!(db_ids_of_value(&v!([1, 2, 3])), vec![1, 2, 3]);
        assert_eq!(db_ids_of_value(&v!(false)), Vec::<i64>::new());
        // recs_parts_of_value: the (model, ids) tuple, or False
        assert!(recs_parts_of_value(&v!(false)).unwrap().is_none());
        let (model, ids) = recs_parts_of_value(&Value::Tuple(vec![v!("res.partner"), v!([1, 2])]))
            .unwrap()
            .expect("a (model, ids) tuple");
        assert_eq!(model, "res.partner");
        assert_eq!(ids, vec![1, 2]);
        // a wrong shape is an internal error
        assert!(recs_parts_of_value(&v!([1, 2])).is_err());
        // falsy_key_value: the `false` key first, then `0`
        assert_eq!(
            falsy_key_value(&vals! {"false": v!("reply@odoo.com")}).unwrap(),
            v!("reply@odoo.com")
        );
        assert_eq!(falsy_key_value(&vals! {"0": v!("reply@odoo.com")}).unwrap(), v!("reply@odoo.com"));
        assert_eq!(falsy_key_value(&vals! {"1": v!("x")}), None);
        // dict_get: the falsy dict gives the default
        assert_eq!(dict_get(&v!(false), "k", v!("d")).unwrap(), v!("d"));
        assert_eq!(dict_get(&v!({"a": 1}), "a", v!("d")).unwrap(), v!(1));
        assert_eq!(dict_get(&v!({"a": 1}), "b", v!("d")).unwrap(), v!("d"));
        // json_dumps keeps the value shape
        assert_eq!(json_dumps(&v!({"a": 1, "b": "x"})), r#"{"a":1,"b":"x"}"#);
    }
}
