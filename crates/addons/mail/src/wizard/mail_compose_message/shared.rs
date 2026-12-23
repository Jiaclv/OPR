//! Shared plumbing of the `mail_compose_message.py` port (unit
//! mail-wiz-mail_compose_message): the module-level helper `_reopen`, the
//! `Value`-boundary shape conversions used by the dynamic calls (contract
//! §13) and the local ports of the two `mail.tools` helpers the wizard uses.
//!
//! Conventions shared with the neighbouring units (mail_template,
//! mail_thread_2, …): a recordset crosses a dynamic call as its ids (an empty
//! recordset as the falsy `False`), and a `{res_id: values}` dict travels as
//! an `Object` keyed by the decimal string of the id (a JSON object cannot
//! carry int keys). Same-class override seams (`_evaluate_res_ids`,
//! `_set_value_from_template`, …) go through `recs.call(...)`, so concrete
//! overrides dispatch; private helpers are called directly.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::prelude::*;
use regex::Regex;

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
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

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(super) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(super) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The `Value` a dynamic call returned, when it must carry one.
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

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(super) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The key of a `res_id` in the render-results dicts (`str(res_id)`).
pub(super) fn res_id_key(res_id: i64) -> String {
    res_id.to_string()
}

/// `hasattr(recordset, method)`: the class knows the method (the probe of the
/// neighbouring units; a unit crate cannot see another unit's file).
pub(super) fn has_method(recs: &Records, method: &str) -> bool {
    recs.class().method_chain(method).is_some()
}

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method takes over a dynamic call (`Domain.iter_legacy()`).
pub(super) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `isinstance(record, self.env.registry['mail.thread.subject.suggested'])`
/// (mail_compose_message.py:256): whether the record's composed class carries
/// the suggested-subject method — the ancestry probe of the ported units (the
/// registry has no `isinstance` test yet).
pub(super) fn is_thread_subject_suggested(recs: &Records) -> bool {
    recs.class().method_chain("_message_get_suggested_subject").is_some()
}

/// `isinstance(record, self.pool['mail.thread'])`
/// (mail_compose_message.py:1398): whether the record's composed class
/// inherits `mail.thread` (the mail_thread_2 convention: the membership of a
/// mail.thread-only method stands in for the ancestry test).
pub(super) fn extends_mail_thread(recs: &Records) -> bool {
    recs.class().method_chain("_message_auto_subscribe").is_some()
}

// ---------------------------------------------------------------------------
// `_reopen` (mail_compose_message.py:19): the action dict reopening the
// composer wizard after an action.
// ---------------------------------------------------------------------------

/// `_reopen(self, res_id, model, context=None)`: save original model in
/// context, because selecting the list of available templates requires a model
/// in context.
pub(super) fn reopen(recs: &Records, res_id: Value, model: &str, context: Option<Object>) -> Object {
    let mut context = context.unwrap_or_default();
    context.insert("default_model".to_string(), Value::from(model));
    vals! {
        // Python: `_('Compose Email')`
        "name": "Compose Email",
        "type": "ir.actions.act_window",
        "view_mode": "form",
        "res_id": res_id,
        "res_model": recs.model_name(),
        "target": "new",
        "context": Value::Object(context),
    }
}

// ---------------------------------------------------------------------------
// Local ports of the two `mail.tools` helpers the wizard uses. The
// `mail/tools/*.py` files have no unit yet; these faithful ports keep the
// wizard usable. INTEGRATION: move them to the shared mail tools module once
// it exists (see the status file).
// ---------------------------------------------------------------------------

/// `mail.tools.parser.parse_res_ids(res_ids, env)` (mail/tools/parser.py:10):
/// returns the already valid list/tuple of int or the literal eval of the
/// string as a list/tuple of int. Void strings / missing values are evaluated
/// as an empty list.
///
/// :raise: ValidationError if the provided res_ids is an incorrect type or
///   invalid format;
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

/// `mail.tools.attachment.extract_attachment_ids_from_html(html)`
/// (mail/tools/attachment.py:5): return the set of attachments ids present as
/// link in the html. The port keeps insertion order instead of the arbitrary
/// set order (the consumer treats it as a set).
pub(super) fn extract_attachment_ids_from_html(html: &str) -> Vec<i64> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"/web/(?:content|image)/([0-9]+)").expect("constant regex"));
    let mut ids: Vec<i64> = Vec::new();
    for capture in RE.captures_iter(html) {
        if let Ok(id) = capture[1].parse::<i64>() {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}
