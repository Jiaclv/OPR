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

/// The dict key an id carries (`Object` keys are strings; Python keys the
/// precommit data dicts by record id — the string form of the id stands in for
/// the id object).
pub(super) fn id_key(id: &Id) -> String {
    match id {
        Id::Db(id) => id.to_string(),
        Id::New(new_id) => new_id.to_string(),
    }
}

/// The `data.setdefault(key, {})` of the Python precommit-data updates: the
/// entry of the shared `Callbacks.data` dict as an `Object`, replacing a
/// non-dict value (only this unit writes these keys).
pub(super) fn data_entry<'a>(data: &'a mut Object, key: &str) -> &'a mut Object {
    let slot = data.entry(key.to_string()).or_insert_with(|| Value::Object(Object::new()));
    if !matches!(slot, Value::Object(_)) {
        *slot = Value::Object(Object::new());
    }
    match slot {
        Value::Object(map) => map,
        _ => unreachable!("normalized to an object above"),
    }
}

/// A recordset reference whose model the Python also reads (`recordset._name`):
/// the `track_records` / `records` arguments of the tracking seams travel as
/// `[model_name, [ids...]]`. A plain id list is accepted with an unknown model.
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

/// The `[model_name, [ids...]]` value of [`model_and_ids_of_value`].
#[allow(dead_code)]
pub(super) fn model_ids_to_value(model: &str, ids: &[Id]) -> Value {
    Value::from_vec([
        Value::from(model),
        Value::from_vec(ids.iter().filter_map(|id| id.as_i64().map(Value::Int)).collect::<Vec<_>>()),
    ])
}

/// The raw bytes of the email message (`Value::Binary`, the RFC 2822 bytes the
/// message crosses the `Value` boundary as — the convention of the ported
/// `ir.mail_server`; a `Value::Str` keeps the str-input form of
/// `message_process`).
fn raw_message_bytes(message: &Value) -> OdooResult<Vec<u8>> {
    match message {
        Value::Binary(bytes) => Ok(bytes.to_vec()),
        Value::Str(text) => Ok(text.as_bytes().to_vec()),
        Value::Null | Value::Bool(false) => Ok(Vec::new()),
        other => Err(OdooError::internal(format!(
            "the raw email message should be bytes, got {}",
            other.py_repr()
        ))),
    }
}

/// The parsed raw message (`mail_parser::Message`), or an empty message for a
/// falsy value.
fn parsed_message(message: &Value) -> OdooResult<mail_parser::Message<'static>> {
    let bytes = raw_message_bytes(message)?;
    mail_parser::MessageParser::default()
        .parse(&bytes)
        .map(|parsed| parsed.into_owned())
        .ok_or_else(|| OdooError::internal("the raw email message could not be parsed"))
}

/// The message headers the routing bodies read on the raw email: the
/// `Return-Path`, `subject` and `To` of `decode_message_header` /
/// `message.get(...)` calls.
#[derive(Clone, Debug, Default)]
pub(super) struct MessageHeaders {
    /// `decode_message_header(message, 'Return-Path')` — every (truthy) value
    /// of the header, joined with `\n`.
    pub return_path: String,
    /// `message.get('subject')` — the first (decoded) value.
    pub subject: String,
    /// `message['To']` — the first value.
    pub to: String,
}

/// The headers of the raw message. `Return-Path` goes through
/// `odoo_tools::mail::decode_message_header` (the port of the Python
/// `decode_message_header`, which scans the raw header block and unfolds the
/// values); `subject` and `To` are the decoded first values of the parser
/// (`message.get(...)` with the SMTP policy).
pub(super) fn message_headers_of(message: &Value) -> OdooResult<MessageHeaders> {
    let parsed = parsed_message(message)?;
    let return_path = odoo_tools::mail::decode_message_header(&parsed, "Return-Path", "\n");
    let subject = parsed.subject().unwrap_or_default().to_string();
    // `message['To']` reads the first value of the header
    let to = odoo_tools::mail::decode_message_header(&parsed, "To", "\n")
        .split('\n')
        .next()
        .unwrap_or_default()
        .to_string();
    Ok(MessageHeaders { return_path, subject, to })
}

/// `message.get_content_type()` (mail_thread.py:1036): the lowercased
/// `maintype/subtype` of the message, `text/plain` when there is no
/// Content-Type header.
pub(super) fn message_content_type_of(message: &Value) -> OdooResult<String> {
    use mail_parser::MimeHeaders as _;
    let parsed = parsed_message(message)?;
    Ok(match parsed.content_type() {
        Some(content_type) => match &content_type.c_subtype {
            Some(subtype) => {
                format!("{}/{}", content_type.c_type.to_lowercase(), subtype.to_lowercase())
            }
            None => content_type.c_type.to_lowercase(),
        },
        None => "text/plain".to_string(),
    })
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
