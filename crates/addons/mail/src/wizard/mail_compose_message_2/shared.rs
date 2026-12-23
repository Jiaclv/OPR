//! Shared plumbing of the `mail_compose_message.py:1479-1756` port (unit
//! mail-wiz-mail_compose_message_2): the `Value`-boundary shape conversions
//! used by the dynamic calls (contract §13) and the local port of the
//! `mail.tools.parser.parse_res_ids` helper.
//!
//! The conventions are those of the mail_compose_message unit (which defines
//! the class; this unit is its pure-`_inherit` extension): a recordset crosses
//! a dynamic call as its ids, and a `{res_id: values}` dict travels as an
//! `Object` keyed by the decimal string of the id. Same-class override seams
//! (`_get_recipients_data`, `_get_blacklist_record_ids`, …) go through
//! `recs.call(...)` so concrete overrides dispatch.

use odoo::prelude::*;
use odoo_orm::prelude::*;

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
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

/// The dict a dynamic call returned.
pub(super) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The key of a `res_id` in the render-results dicts (`str(res_id)`).
pub(super) fn res_id_key(res_id: i64) -> String {
    res_id.to_string()
}

/// `isinstance(self.env[self.model], self.pool['mail.thread.blacklist'])`
/// (mail_compose_message.py:1610): whether the composed class inherits
/// `mail.thread.blacklist`, probed through a method only that mixin defines.
pub(super) fn extends_mail_thread_blacklist(recs: &Records) -> bool {
    recs.class().method_chain("_assert_primary_email").is_some()
}

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method takes over a dynamic call (`Domain.iter_legacy()`).
pub(super) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `mail.tools.parser.parse_res_ids(res_ids, env)` (mail/tools/parser.py:10):
/// returns the already valid list/tuple of int or the literal eval of the
/// string as a list/tuple of int. Void strings / missing values are evaluated
/// as an empty list.
///
/// :raise: ValidationError if the provided res_ids is an incorrect type or
///   invalid format;
///
/// The `mail/tools/*.py` files have no unit yet; this faithful port (already
/// carried by the mail_compose_message unit) goes away once they are.
pub(super) fn parse_res_ids(res_ids: &Value) -> OdooResult<Vec<i64>> {
    // Python: `if is_list_of(res_ids, int) or not res_ids: return res_ids`
    if odoo_tools::misc::is_list_of(res_ids, Value::is_number) || !res_ids.is_truthy() {
        return Ok(res_ids
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_i64)
            .collect());
    }
    // Python: `error_msg = env._("Invalid res_ids %(res_ids_str)s (type %(res_ids_type)s)", ...)`
    let error = || {
        OdooError::validation(format!(
            "Invalid res_ids {} (type {})",
            match res_ids {
                // Python prints a string argument raw through `%s`
                Value::Str(text) => text.clone(),
                other => other.py_repr(),
            },
            res_ids.type_name(),
        ))
    };
    let Some(text) = res_ids.as_str() else {
        return Err(error());
    };
    // Python: `res_ids = ast.literal_eval(res_ids)` (a ValueError becomes a
    // ValidationError)
    let evaluated = odoo_tools::safe_eval::const_eval(text).map_err(|_| error())?;
    // Python: `if not is_list_of(res_ids, int): raise ValidationError(error_msg)`
    if !odoo_tools::misc::is_list_of(&evaluated, Value::is_number) {
        return Err(error());
    }
    Ok(evaluated
        .as_slice()
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_i64)
        .collect())
}

/// `[email for email in mail_to if email not in seen and not seen.add(email)]`
/// (mail_compose_message.py:1659): deduplicate keeping the first occurrence
/// (Python's ordered-dedup idiom over a set of seen items).
pub(super) fn unique_keep_order(emails: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    emails
        .into_iter()
        .filter(|email| seen.insert(email.clone()))
        .collect()
}

/// `tools.mail.email_split_and_format(email_to)` of a possibly falsy value:
/// the Python source would raise on `None`; the port reads falsy values as an
/// empty string (deviation of the ported mail units).
pub(super) fn email_split_and_format_of(value: &Value) -> Vec<String> {
    match value.as_str() {
        Some(text) => odoo_tools::mail::email_split_and_format(text),
        None => Vec::new(),
    }
}

/// The id of the recipient command `[4, pid, 0]` when it is truthy
/// (mail_compose_message.py:1637: `if recipient_command[1]`).
pub(super) fn recipient_command_pid(command: &Value) -> Option<i64> {
    let pid = command.as_slice()?.get(1)?;
    pid.as_i64().filter(|pid| *pid != 0)
}
