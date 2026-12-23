//! Shared plumbing of the `discuss_channel.py:85-1579` port (unit
//! mail-mdl-discuss_discuss_channel_2): the `Value`-boundary conversions of
//! the dynamic calls (contract §13), local copies of the module-level
//! predicates of discuss_channel.py:48-82 (they live in the
//! discuss_discuss_channel unit at integration) and the sentinel conventions.

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// The dynamic-call plumbing (the same helpers as mail_message_2.rs and
// mail_thread_2/shared.rs use — a recordset crosses a dynamic call as its ids)
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record.
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value).
pub(super) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// `self.ids` as the list of int `Value`s an SQL parameter or a domain leaf
/// carries.
pub(super) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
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

/// The first database id a recordset-carrying value stands for (`partner.id` of
/// the Python code; `False` for an empty recordset).
pub(super) fn first_id_of_value(value: &Value) -> Value {
    ids_of_value(value)
        .first()
        .map(|id| id.to_value())
        .unwrap_or(Value::Bool(false))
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

/// The recordset a dynamic call returned (`Ret::Value` is an error, like
/// Python receiving something else than a recordset).
pub(super) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The recordset a dynamic-call value stands for, browsed on the model of
/// ``recs`` (the receiver knows the comodel).
pub(super) fn recs_of_value(value: &Value, recs: &Records) -> Records {
    recs.browse(ids_of_value(value))
}

/// The dict key an id carries (`Object` keys are strings).
pub(super) fn id_key(id: &Id) -> String {
    match id {
        Id::Db(id) => id.to_string(),
        Id::New(new_id) => new_id.to_string(),
    }
}

/// A domain leaf as a `Value` (the port's list form of `('a', '=', 5)`).
pub(super) fn leaf(field: &str, operator: &str, value: impl Into<Value>) -> Value {
    Value::from_vec([v!(field), v!(operator), value.into()])
}

/// A recordset encoded to travel through a dynamic call: `[model, [ids]]`
/// (a `Value` cannot hold a recordset, contract §14; the receiver decodes it
/// with [`records_of_value`] on the model it knows).
pub(super) fn value_of_records(recs: &Records) -> Value {
    v!([
        recs.model_name(),
        Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
    ])
}

/// A recordset that travelled through a dynamic call as `[model, [ids]]`
/// (see [`value_of_records`]); a falsy value reads as no record.
pub(super) fn records_of_value(env: &Environment, value: &Value) -> OdooResult<Option<Records>> {
    let Some(parts) = value.as_slice().filter(|parts| parts.len() == 2) else {
        if value.is_truthy() {
            return Err(OdooError::internal(format!(
                "expected a recordset as [model, ids], got {}",
                value.py_repr()
            )));
        }
        return Ok(None);
    };
    let Some(model_name) = parts[0].as_str() else {
        return Err(OdooError::internal(format!(
            "expected a model name in {}, got {}",
            value.py_repr(),
            parts[0].py_repr()
        )));
    };
    if !env.contains_model(model_name) {
        return Err(OdooError::internal(format!("KeyError: {model_name}")));
    }
    Ok(Some(env.model(model_name).browse(ids_of_value(&parts[1]))))
}

/// `user, guest = self.env["res.users"]._get_current_persona()`: decode the
/// persona the method returned.
///
/// The Python method returns a pair of recordsets (res.users, mail.guest); a
/// `Value` cannot hold recordsets (contract §14), so the wire shape is
/// `[[model, [ids]], [model, [ids]]]` — the convention of
/// mail_message_link_preview.rs, fixed with the unit porting
/// `res.users._get_current_persona` (mail-mdl-res_role).
pub(super) async fn current_persona(recs: &Records) -> OdooResult<(Option<Records>, Option<Records>)> {
    let ret = recs.model("res.users").call("_get_current_persona", &[], &Object::new()).await?;
    let value = ret_value(ret, "res.users._get_current_persona")?;
    let Some(pair) = value.as_slice().filter(|pair| pair.len() == 2) else {
        return Err(OdooError::internal(format!(
            "res.users._get_current_persona did not return a pair, got {}",
            value.py_repr()
        )));
    };
    let user = records_of_value(recs.env(), &pair[0])?;
    let guest = records_of_value(recs.env(), &pair[1])?;
    Ok((user, guest))
}

/// `tools.format_list(self.env, parts)` (the Python helper lives in
/// `odoo/tools/i18n.py`; the port calls the `odoo-tools` twin, which runs
/// Babel's list patterns on the CLDR data embedded in `i18n::cldr`).
pub(super) fn format_list(items: &[Value]) -> OdooResult<String> {
    odoo_tools::i18n::format_list(&Value::Null, items, "standard", None)
}

// ---------------------------------------------------------------------------
// The module-level predicates of discuss_channel.py:48-82 — local copies of
// the `discuss_discuss_channel` unit's functions. INTEGRATION: call
// `crate::models::discuss_discuss_channel::{is_channel, is_videocall,
// is_meeting, is_channel_or_group}` instead once the units merge. The Store
// predicates of `_sync_field_names` (discuss_channel.py:732-735) and unit 3's
// store fields use them.
// ---------------------------------------------------------------------------

/// `is_channel(channel)` (discuss_channel.py:48): the channel type is
/// 'channel'.
#[allow(dead_code)]
pub(super) async fn is_channel(channel: &Records) -> OdooResult<bool> {
    Ok(channel.get("channel_type").await?.as_str() == Some("channel"))
}

/// `is_videocall(channel)` (discuss_channel.py:57): the channel is displayed as
/// a full screen video call.
#[allow(dead_code)]
pub(super) async fn is_videocall(channel: &Records) -> OdooResult<bool> {
    Ok(channel.get("default_display_mode").await?.as_str() == Some("video_full_screen"))
}

/// `is_meeting(channel)` (discuss_channel.py:66): the channel hosts a video
/// call meeting or is a thread of one.
#[allow(dead_code)]
pub(super) async fn is_meeting(channel: &Records) -> OdooResult<bool> {
    Ok(is_videocall(channel).await? || channel.get("parent_channel_id").await?.is_truthy())
}

/// `is_channel_or_group(channel)` (discuss_channel.py:75): the channel type is
/// 'channel' or 'group'.
#[allow(dead_code)]
pub(super) async fn is_channel_or_group(channel: &Records) -> OdooResult<bool> {
    let channel_type = channel.get("channel_type").await?;
    Ok(channel_type.as_str() == Some("channel") || channel_type.as_str() == Some("group"))
}

// ---------------------------------------------------------------------------
// Sentinel conventions (the Python sentinels are module objects that cannot
// cross the `Value` boundary; both sides must agree on the marker — see the
// status file's "For the integrator")
// ---------------------------------------------------------------------------

/// `POST_LEAVE_MESSAGE` (discuss_channel_member.py:19, `object()`): the
/// context-marker the `unlink` of a member reads as "post a leave message".
/// The port carries the marker string in the context.
pub(crate) const POST_LEAVE_MESSAGE: &str = "__post_leave_message__";

/// `discuss.channel.member._bypass_create_check` (a per-class dict compared by
/// identity): the context-marker the member `create` reads to skip its access
/// check. The port carries the marker string in the context.
pub(crate) const BYPASS_CREATE_CHECK: &str = "__bypass_create_check__";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// `psycopg2.OperationalError`: the SQL error classes psycopg2 reports as
/// operational (connection failures, cancels, the rollback family —
/// serialization / deadlock / lock timeouts — and admin shutdowns). The port
/// cannot name the psycopg2 class, so the SQLSTATE kinds stand in for it.
pub(super) fn is_operational_error(err: &OdooError) -> bool {
    use odoo::exceptions::SqlErrorKind as K;
    let OdooError::Sql(sql) = err else { return false };
    matches!(
        sql.kind,
        K::ConnectionException
            | K::ConnectionFailure
            | K::SqlClientUnableToEstablishSqlConnection
            | K::QueryCanceled
            | K::SerializationFailure
            | K::DeadlockDetected
            | K::LockNotAvailable
            | K::AdminShutdown
            | K::InternalError
    )
}
