//! Shared plumbing of the `mail_thread.py:1578-3041` port (unit
//! mail-mdl-mail_thread_3): the `Value`-boundary shape conversions used by the
//! dynamic calls (contract §13) and the raw-email helpers.
//!
//! The email messages cross the `Value` boundary as raw RFC 2822 bytes (the
//! convention of the ported `ir.mail_server` and of the mail_thread_2 unit);
//! the recordsets Python keeps inside `message_dict` (`bounced_partner`,
//! `bounced_message`) and inside the gateway routes travel as ids. The MIME
//! parsing is done with the `mail-parser` crate (`odoo_tools::mail` builds on
//! it too).

use odoo::prelude::*;
use odoo_orm::prelude::*;

// the `content_type()` / `content_disposition()` / `content_id()` accessors of
// the mail-parser parts are trait methods
use mail_parser::MimeHeaders;

/// Insert ``value`` at the end of ``list`` unless already present — the
/// insertion-ordered stand-in for Python `set` (whose iteration order is
/// arbitrary; the port keeps insertion order).
fn push_unique(list: &mut Vec<String>, value: String) {
    if !list.contains(&value) {
        list.push(value);
    }
}

/// `BAD_CONTENT_TYPES` (mail_thread.py:65): attachment content types replaced
/// by `application/octet-stream`. The same constant is declared by the
/// `mail_thread.rs` unit (unit mail-mdl-mail_thread); this local copy goes
/// away once the units are merged.
pub(super) const BAD_CONTENT_TYPES: &[&str] =
    &["binary/octet-stream", "*/*", "bin/plain", "drawing/x-dwf"];

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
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

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(super) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The key of a falsy record id (Python `None`/`False` keys of the
/// found-results dicts, e.g. the tool usage of `_partner_find_from_emails` on
/// an empty recordset).
pub(super) fn falsy_id_key() -> String {
    "False".to_string()
}

/// `hasattr(recordset, method)`: the class knows the method.
pub(super) fn has_method(recs: &Records, method: &str) -> bool {
    recs.class().method_chain(method).is_some()
}

/// `isinstance(record, self.pool['mail.thread'])`: whether the record's
/// composed class inherits `mail.thread`. The registry has no ancestry test
/// yet, so the membership of a mail.thread-only method (`_message_auto_subscribe`)
/// in the class stands in for it (the convention of the mail_thread_2 unit).
pub(super) fn extends_mail_thread(recs: &Records) -> bool {
    recs.class().method_chain("_message_auto_subscribe").is_some()
}

/// The raw RFC 2822 bytes a message `Value` carries. Python type-checks the
/// `EmailMessage` instances (`if not isinstance(message, EmailMessage):
/// raise ValueError(...)`); in the port a message is its raw bytes
/// (`Value::Binary`), or text that gets encoded.
pub(super) fn message_bytes_of(message: &Value) -> OdooResult<Vec<u8>> {
    match message {
        Value::Binary(bytes) => Ok(bytes.as_slice().to_vec()),
        Value::Str(text) => Ok(text.as_bytes().to_vec()),
        other => Err(OdooError::user(format!(
            "Message should be a valid EmailMessage instance, got {}",
            other.type_name(),
        ))),
    }
}

/// Parse raw RFC 2822 bytes into a `mail_parser::Message` (the ownership is
/// moved out of the input slice, so the parsed message can outlive it).
pub(super) fn parse_message(bytes: &[u8]) -> OdooResult<mail_parser::Message<'static>> {
    mail_parser::MessageParser::default()
        .parse(bytes)
        .map(|message| message.into_owned())
        .ok_or_else(|| OdooError::internal("the raw message could not be parsed (no headers found)"))
}

/// `part.get_content_type()`: the full MIME type of a part (Python defaults to
/// `text/plain` when the part carries no Content-Type header).
pub(super) fn part_content_type(part: &mail_parser::MessagePart) -> String {
    match part.content_type() {
        Some(content_type) => match content_type.subtype() {
            Some(subtype) => format!("{}/{}", content_type.ctype(), subtype),
            None => content_type.ctype().to_string(),
        },
        None => "text/plain".to_string(),
    }
}

/// Whether the part carries a raw Content-Type header (`part.get('Content-Type')`).
pub(super) fn has_content_type_header(part: &mail_parser::MessagePart) -> bool {
    part.headers().iter().any(|header| header.name().eq_ignore_ascii_case("Content-Type"))
}

/// `part.get_filename()`: the `filename` attribute of Content-Disposition, or
/// the `name` attribute of Content-Type.
pub(super) fn part_filename(part: &mail_parser::MessagePart) -> Option<String> {
    part.content_disposition()
        .and_then(|disposition| disposition.attribute("filename"))
        .or_else(|| part.content_type().and_then(|content_type| content_type.attribute("name")))
        .map(str::to_string)
}

/// `part.get_content_charset()`: the `charset` attribute of Content-Type.
pub(super) fn part_charset(part: &mail_parser::MessagePart) -> Option<String> {
    part.content_type()
        .and_then(|content_type| content_type.attribute("charset"))
        .map(str::to_string)
}

/// The MIME parts of a message in `message.walk()` order (depth-first
/// pre-order, multiparts included).
pub(super) fn walk_parts(message: &mail_parser::Message, out: &mut Vec<u32>) {
    fn walk(message: &mail_parser::Message, part_id: u32, out: &mut Vec<u32>) {
        out.push(part_id);
        if let Some(sub_parts) = message.part(part_id).and_then(|part| part.sub_parts()) {
            for sub in sub_parts.iter().copied() {
                walk(message, sub, out);
            }
        }
    }
    walk(message, 0, out);
}

/// The `sorted`-key items of the recipient sets of `message_parse`
/// (mail_thread.py:1929-1936): Python computes them with `set` operations
/// whose iteration order is arbitrary; the port keeps insertion order
/// (deduplicated `Vec`s), which is deterministic. Returns `(recipients,
/// recipients_cc, to, cc)`.
pub(super) fn recipient_sets(
    delivered_to: Vec<String>,
    to: Vec<String>,
    resent_to: Vec<String>,
    cc: Vec<String>,
    resent_cc: Vec<String>,
) -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
    let mut recipients_cc = Vec::new();
    for email in cc.iter().chain(resent_cc.iter()) {
        push_unique(&mut recipients_cc, email.clone());
    }
    let mut recipients = Vec::new();
    for email in to.iter() {
        push_unique(&mut recipients, email.clone());
    }
    for email in delivered_to.iter() {
        if !recipients_cc.contains(email) {
            push_unique(&mut recipients, email.clone());
        }
    }
    for email in resent_to.iter() {
        push_unique(&mut recipients, email.clone());
    }
    let mut recipients_cc_only = recipients_cc.clone();
    recipients_cc_only.retain(|email| !recipients.contains(email));
    let mut email_to_list = Vec::new();
    for email in to.iter() {
        push_unique(&mut email_to_list, email.clone());
    }
    for email in delivered_to.iter() {
        if !cc.contains(email) {
            push_unique(&mut email_to_list, email.clone());
        }
    }
    (recipients, recipients_cc_only, email_to_list, cc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_recipient_sets_match_the_python_set_formulas() {
        // mail_thread.py:1929-1936
        // recipients = to | (delivered_to - recipients_cc) | resent_to
        // recipients_cc = (cc | resent_cc) - recipients
        // to = to | (delivered_to - cc); cc = cc
        let (recipients, recipients_cc, to_list, cc_list) = recipient_sets(
            vec!["deliv@example.com".into(), "to@example.com".into(), "cc@example.com".into()],
            vec!["to@example.com".into()],
            vec!["resent@example.com".into()],
            vec!["cc@example.com".into()],
            vec!["resent-cc@example.com".into()],
        );
        assert_eq!(recipients, vec!["to@example.com", "deliv@example.com", "resent@example.com"]);
        // cc@example.com was excluded from `recipients` (it is a cc), so it
        // stays in `recipients_cc` — `recipients_cc.difference(recipients)`
        assert_eq!(recipients_cc, vec!["cc@example.com", "resent-cc@example.com"]);
        assert_eq!(to_list, vec!["to@example.com", "deliv@example.com"]);
        assert_eq!(cc_list, vec!["cc@example.com"]);
    }

    #[test]
    fn test_message_bytes_of_shapes() {
        assert_eq!(message_bytes_of(&v!("text")).unwrap(), b"text".to_vec());
        assert_eq!(message_bytes_of(&Value::binary(b"raw")).unwrap(), b"raw".to_vec());
        let error = message_bytes_of(&v!(1)).unwrap_err();
        assert!(format!("{error}").contains("Message should be a valid EmailMessage instance"));
    }

    #[test]
    fn test_parse_message_and_walk_parts() {
        let raw = b"Content-Type: multipart/mixed; boundary=\"BOUND\"\r\n\
                   \r\n\
                   --BOUND\r\n\
                   Content-Type: text/plain\r\n\
                   \r\n\
                   hello\r\n\
                   --BOUND\r\n\
                   Content-Type: application/octet-stream; name=\"a.bin\"\r\n\
                   Content-Disposition: attachment; filename=\"a.bin\"\r\n\
                   \r\n\
                   DATA\r\n\
                   --BOUND--\r\n";
        let message = parse_message(raw).unwrap();
        let mut parts = Vec::new();
        walk_parts(&message, &mut parts);
        // the multipart container, then its two leaves, in walk order
        assert_eq!(parts.len(), 3);
        let leaf1 = message.part(parts[1]).unwrap();
        assert_eq!(part_content_type(leaf1), "text/plain");
        assert_eq!(leaf1.text_contents(), Some("hello"));
        let leaf2 = message.part(parts[2]).unwrap();
        assert_eq!(part_filename(leaf2).as_deref(), Some("a.bin"));
        assert_eq!(leaf2.contents(), b"DATA");
    }
}
