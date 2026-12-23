//! The incoming-email parsing of `mail.thread` (`mail_thread.py:1578-2079`):
//! `message_new` / `message_update` (the thread hooks), the bounce hooks and
//! the whole `message_parse` chain (payload extraction, bounce extraction,
//! parent lookup and the record-based post-processing).
//!
//! The email crosses the `Value` boundary as raw RFC 2822 bytes; the recordsets
//! Python keeps inside `message_dict` (`bounced_partner`, `bounced_message`)
//! travel as ids. The registered methods of this unit call each other through
//! `recs.call(...)` exactly like the Python `self.xxx()` calls, so concrete
//! overrides dispatch (the mail_thread_2 convention).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

// the `content_type()` / `content_disposition()` / `content_id()` accessors of
// the mail-parser parts are trait methods
use mail_parser::MimeHeaders;

use super::shared::{
    db_id, db_ids_of_value, has_content_type_header, has_method, message_bytes_of, parse_message,
    part_charset, part_content_type, part_filename, rec_ids_value, recipient_sets, ret_value,
    walk_parts, BAD_CONTENT_TYPES,
};

/// `_logger.warning(...)` of the payload walk goes through the `log` macros
/// with the Python logger name as target.

/// `decode_message_header(message, header, separator=' ')` on the raw bytes of
/// a message value.
fn header_of(message: &mail_parser::Message<'_>, header: &str, separator: &str) -> String {
    odoo_tools::mail::decode_message_header(message, header, separator)
}

/// `str.partition(sep)` with the truthiness test of
/// `all(mimetype.partition('/'))` (mail_thread.py:1742): all three parts are
/// non-empty.
fn mimetype_parts_are_truthy(mimetype: &str) -> bool {
    match mimetype.find('/') {
        Some(index) => index > 0 && index + 1 < mimetype.len(),
        None => false,
    }
}

method! {
    /// `message_new(self, msg_dict, custom_values=None)` (mail_thread.py:1578):
    /// called by ``message_process`` when a new message is received for a given
    /// thread model, if the message did not belong to an existing thread. The
    /// default behavior is to create a new record of the corresponding model
    /// (based on some very basic info extracted from the message). Additional
    /// behavior may be implemented by overriding this method.
    ///
    /// :param dict msg_dict: a map containing the email details and
    ///     attachments. See ``message_process`` and ``mail.message.parse`` for
    ///     details.
    /// :param dict custom_values: optional dictionary of additional field
    ///     values to pass to create() when creating the new thread record. Be
    ///     careful, these values may override any other values coming from the
    ///     message.
    /// :return: the newly created thread record (the Python id of it crosses
    ///     the `Value` boundary as its id)
    pub async fn message_new(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let msg_dict_value: Value = p.get("msg_dict", Value::Null)?;
        let custom_values: Value = p.get("custom_values", Value::Null)?;
        p.done()?;
        let msg_dict = Object::from_value(&msg_dict_value)?;
        let mut data = match &custom_values {
            Value::Object(values) => values.clone(),
            _ => Object::new(),
        };
        let model_fields = recs.fields_get(None, None).await?;
        // `self._rec_name or 'name'`
        let name_field = recs.class().rec_name().unwrap_or("name").to_string();
        if model_fields.contains_key(&name_field) && !data.get(&name_field).is_some_and(Value::is_truthy) {
            data.insert(name_field.clone(), msg_dict.get("subject").cloned().unwrap_or(v!("")));
        }

        let primary_email = ret_value(
            recs.call("_mail_get_primary_email_field", &[], &Object::new()).await?,
            "_mail_get_primary_email_field",
        )?;
        if primary_email.is_truthy() && msg_dict.get("email_from").is_some_and(Value::is_truthy) {
            data.insert(primary_email.to_string(), msg_dict.get("email_from").cloned().unwrap_or(Value::Null));
        }

        Ok(Ret::Records(recs.create(vec![data]).await?))
    }
}

method! {
    /// `message_update(self, msg_dict, update_vals=None)` (mail_thread.py:1612):
    /// called by ``message_process`` when a new message is received for an
    /// existing thread. The default behavior is to update the record with
    /// update_vals taken from the incoming email. Additional behavior may be
    /// implemented by overriding this method.
    pub async fn message_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _msg_dict: Value = p.get("msg_dict", Value::Null)?;
        let update_vals: Value = p.get("update_vals", Value::Null)?;
        p.done()?;
        if update_vals.is_truthy() {
            let values = Object::from_value(&update_vals)?;
            recs.write(values).await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_message_receive_bounce(self, email, partner)` (mail_thread.py:1630):
    /// called by ``message_process`` when a bounce email (such as Undelivered
    /// Mail Returned to Sender) is received for an existing thread. The default
    /// behavior is to do nothing. This method is meant to be overridden in
    /// various modules to add some specific behavior like blacklist management
    /// or mass mailing statistics update. check is an integer ``message_bounce``
    /// column exists. If it is the case, its content is incremented.
    pub async fn _message_receive_bounce(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _email: String = p.get("email", String::new())?;
        let _partner: Value = p.get("partner", Value::Null)?;
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_message_reset_bounce(self, email)` (mail_thread.py:1643): called by
    /// ``message_process`` when an email is considered as not being a bounce.
    /// The default behavior is to do nothing. This method is meant to be
    /// overridden in various modules to add some specific behavior like
    /// blacklist management.
    pub async fn _message_reset_bounce(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _email: String = p.get("email", String::new())?;
        p.done()?;
        Ok(Ret::None)
    }
}

/// The body of [`_message_parse_extract_payload_postprocess`], shared with
/// `_message_parse_extract_payload` (which goes through the registered seam).
pub(super) fn message_parse_extract_payload_postprocess_impl(
    body: &str,
    attachments: &[Value],
) -> OdooResult<(String, Vec<Value>)> {
    if body.trim().is_empty() {
        return Ok((body.to_string(), attachments.to_vec()));
    }
    // Python catches the ValueError of `lxml.html.fromstring` on XHTML input
    // carrying an encoding declaration and retries with the utf-8 bytes;
    // html5ever handles both shapes, so the port parses once.
    let (mut dom, root, _single) = odoo_tools::mail::fromstring(body)?;
    let mut postprocessed = false;
    let mut to_remove: Vec<usize> = Vec::new();
    for node in dom.iter_elements(root) {
        let class = dom.attr(node, "class").unwrap_or_default();
        let summary = dom.attr(node, "summary").unwrap_or_default();
        if class.contains("o_mail_notification") || summary.contains("o_mail_notification") {
            postprocessed = true;
            if dom.parent(node).is_some() {
                to_remove.push(node);
            }
        }
        if dom.tag(node) == Some("img") {
            let src = dom.attr(node, "src").unwrap_or_default();
            if let Some(cid) = src.split_once(':').filter(|(scheme, _)| *scheme == "cid").map(|(_, cid)| cid) {
                // related attachment: the (fname, content, info) tuples whose
                // info dict carries this cid
                let related = attachments.iter().find(|attachment| {
                    attachment
                        .idx(2)
                        .and_then(|info| info.get("cid"))
                        .and_then(Value::as_str)
                        .is_some_and(|info_cid| info_cid == cid)
                });
                if let Some(attachment) = related {
                    let filename = attachment.idx(0).map(Value::to_string).unwrap_or_default();
                    dom.set_attr(node, "data-filename", Some(&filename));
                    postprocessed = true;
                }
            }
        }
    }
    for node in to_remove {
        // `node.getparent().remove(node)` — a node already detached together
        // with its parent is skipped (lxml would fail on the second removal)
        if dom.is_live(node) && dom.parent(node).is_some() {
            dom.drop_tree(node);
        }
    }
    if postprocessed {
        // `etree.tostring(root, pretty_print=False, encoding='unicode')` — the
        // XML method is lxml's default; the body becomes a Markup (the port
        // carries pre-rendered HTML as the string)
        return Ok((odoo_tools::mail::dom_serialize(&dom, root, "xml"), attachments.to_vec()));
    }
    Ok((body.to_string(), attachments.to_vec()))
}

method! {
    /// `_message_parse_extract_payload_postprocess(self, message, payload_dict)`
    /// (mail_thread.py:1653): perform some cleaning / postprocess in the body
    /// and attachments extracted from the email. Note that this processing is
    /// specific to the mail module, and should not contain security or generic
    /// html cleaning. Indeed those aspects should be covered by the
    /// html_sanitize method located in mail.
    pub async fn _message_parse_extract_payload_postprocess(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _message: Value = p.get("message", Value::Null)?;
        let payload_dict_value: Value = p.get("payload_dict", Value::Null)?;
        p.done()?;
        let _ = recs;
        let payload_dict = Object::from_value(&payload_dict_value)?;
        let body = payload_dict.get("body").map(Value::to_string).unwrap_or_default();
        let attachments = payload_dict
            .get("attachments")
            .and_then(Value::as_slice)
            .map(<[Value]>::to_vec)
            .unwrap_or_default();
        let (body, attachments) = message_parse_extract_payload_postprocess_impl(&body, &attachments)?;
        Ok(Ret::Value(Value::Object(vals! {
            "body": body,
            "attachments": Value::from_vec(attachments),
        })))
    }
}

method! {
    /// `_message_parse_extract_payload(self, message, message_dict,
    /// save_original=False)` (mail_thread.py:1692): extract body as HTML and
    /// attachments from the mail message.
    pub async fn _message_parse_extract_payload(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        let save_original: bool = p.get("save_original", false)?;
        p.done()?;
        let message_dict = Object::from_value(&message_dict_value)?;
        let (body, attachments) =
            message_parse_extract_payload_impl(recs, &message, &message_dict, save_original).await?;
        Ok(Ret::Value(Value::Object(vals! {
            "body": body,
            "attachments": Value::from_vec(attachments),
        })))
    }
}

/// The pure part of [`_message_parse_extract_payload`]: the MIME walk filling
/// the body and the attachment list (`walk_and_extract` has no database or
/// registry access).
pub(super) fn walk_and_extract(
    parsed: &mail_parser::Message<'_>,
    message_dict: &Object,
    attachments: &mut Vec<Value>,
) -> OdooResult<String> {
    let mut body = String::new();
    // the `save_original` attachment is pushed by the caller before the walk
    let root = parsed.root_part();
    let root_content_type = part_content_type(root);
    let root_maintype = root_content_type.split('/').next().unwrap_or_default().to_string();
    // Be careful, content-type may contain tricky content like in the
    // following example so test the MIME type with startswith()
    //
    // Content-Type: multipart/related;
    //   boundary="_004_3f1e4da175f349248b8d43cdeb9866f1AMSPR06MB343eurprd06pro_";
    //   type="text/html"
    if root_maintype == "text" {
        body = root.text_contents().unwrap_or_default().to_string();
        if root_content_type == "text/plain" {
            // text/plain -> <pre/>
            body = odoo_tools::mail::append_content_to_html("", &body, true, true, None, true);
        } else if root_content_type == "text/html" {
            // we only strip_classes here everything else will be done in by html field of mail.message
            body = odoo_tools::mail::html_sanitize(
                Some(&body), true, false, false, false, true, true, false, true, "unicode",
            )?
            .unwrap_or_default();
        }
        return Ok(body);
    }

    let mut alternative = false;
    let mut mixed = false;
    let mut html = false;
    let is_bounce = message_dict.get("is_bounce").is_some_and(Value::is_truthy);
    let mut part_ids = Vec::new();
    walk_parts(parsed, &mut part_ids);
    for part_id in part_ids {
        let Some(part) = parsed.part(part_id) else {
            continue;
        };
        if is_bounce && !body.is_empty() {
            // bounce email, keep only the first body and ignore
            // the parent email that might be added at the end
            // (e.g. for outlook / yahoo bounce email)
            break;
        }
        let content_type_full = part_content_type(part);
        if content_type_full == "multipart/alternative" {
            alternative = true;
        }
        if content_type_full == "multipart/mixed" {
            mixed = true;
        }
        if part.content_type().is_some_and(|ct| ct.ctype() == "multipart") {
            continue; // skip container
        }

        let filename = part_filename(part); // I may not properly handle all charsets

        // the Python mutates the Content-Type header of the part; the port's
        // parts are immutable, so the mutations become the `mimetype` local
        // that drives the classification (the rewritten parameters are only
        // cosmetic in the Python, the classification reads type/subtype only)
        let mut mimetype = if !has_content_type_header(part) {
            log::warn!(
                target: "odoo.addons.mail.models.mail_thread",
                "Message {:?} has no Content-Type, assuming 'application/octet-stream'",
                parsed.header_raw("Message-Id").unwrap_or(""),
            );
            "application/octet-stream".to_string()
        } else {
            match part.content_type() {
                Some(ct) => match ct.subtype() {
                    Some(subtype) => format!("{}/{}", ct.ctype(), subtype),
                    None => ct.ctype().to_string(),
                },
                None => "application/octet-stream".to_string(),
            }
        };
        if !mimetype_parts_are_truthy(&mimetype) || BAD_CONTENT_TYPES.contains(&mimetype.as_str()) {
            log::warn!(
                target: "odoo.addons.mail.models.mail_thread",
                "Message {:?} containing an unexpected Content-Type {:?}, assuming 'application/octet-stream'",
                parsed.header_raw("Message-Id").unwrap_or(""),
                mimetype,
            );
            mimetype = "application/octet-stream".to_string();
        } else if mimetype.starts_with("pdf") {
            log::warn!(
                target: "odoo.addons.mail.models.mail_thread",
                "Message {:?} containing an unexpected Content-Type {:?}, assuming 'application/pdf'",
                parsed.header_raw("Message-Id").unwrap_or(""),
                mimetype,
            );
            mimetype = "application/pdf".to_string();
        }

        // for text/* with omitted charset, the charset is assumed to be ASCII
        // by the `email` module although the payload might be in UTF8; the
        // `set_charset('utf-8')` of the Python has no equivalent here: the
        // decoding already happened with the mail-parser charset handling
        let charset = part_charset(part);

        let content_disposition = part
            .content_disposition()
            .map(|disposition| disposition.ctype().trim().to_string())
            .unwrap_or_default();
        let is_attachment =
            filename.is_some() || content_disposition.starts_with("attachment");
        let mut content: Option<Value> = None;
        if is_attachment {
            // `part.get_payload(decode=True)`
            content = Some(Value::binary(part.contents().to_vec()));
        }
        if content.is_none() {
            // `part.get_content()` — parts holding a message, such as a
            // forwarded eml, decode to the nested message; the port carries it
            // as its raw bytes (the attachment pipeline only serializes it)
            content = Some(if part.is_text() {
                Value::from(part.text_contents().unwrap_or_default().to_string())
            } else if let Some(nested) = part.message() {
                Value::binary(nested.raw_message().to_vec())
            } else {
                Value::binary(part.contents().to_vec())
            });
        }
        let mut info = Object::new();
        info.insert("encoding".to_string(), match &charset {
            Some(charset) => v!(charset.as_str()),
            None => Value::Null,
        });
        let content = content.unwrap_or(Value::Null);
        // 0) Inline Attachments -> attachments, with a third part in the tuple to match cid / attachment
        let content_id = part
            .content_id()
            .map(|cid| cid.trim_matches(|c| c == '>' || c == '<').to_string());
        if let Some(filename) = &filename {
            if let Some(cid) = &content_id {
                info.insert("cid".to_string(), v!(cid.as_str()));
                attachments.push(Value::from_vec([
                    v!(filename.as_str()),
                    content.clone(),
                    Value::Object(info.clone()),
                ]));
                continue;
            }
        }
        // 1) Explicit Attachments -> attachments
        if is_attachment {
            attachments.push(Value::from_vec([
                v!(filename.as_deref().unwrap_or("attachment")),
                content.clone(),
                Value::Object(info.clone()),
            ]));
            continue;
        }
        let content_text = content.as_str().map(str::to_string).unwrap_or_default();
        // 2) text/plain -> <pre/>
        if mimetype == "text/plain" && !(alternative && !body.is_empty()) {
            body = odoo_tools::mail::append_content_to_html(&body, &content_text, true, true, None, true);
        // 3) text/html -> raw
        } else if mimetype == "text/html" {
            // multipart/alternative have one text and a html part, keep only the second
            if alternative && !(html && mixed) {
                body = content_text.clone();
            } else {
                // mixed allows several html parts, append html content
                body = odoo_tools::mail::append_content_to_html(&body, &content_text, false, false, None, true);
            }
            html = html || !content_text.is_empty();
            // we only strip_classes here everything else will be done in by html field of mail.message
            body = odoo_tools::mail::html_sanitize(
                Some(&body), true, false, false, false, true, true, false, true, "unicode",
            )?
            .unwrap_or_default();
        // 4) Anything else -> attachment
        } else {
            attachments.push(Value::from_vec([
                v!(filename.as_deref().unwrap_or("attachment")),
                content.clone(),
                Value::Object(info),
            ]));
        }
    }
    Ok(body)
}

/// The body of [`_message_parse_extract_payload`], shared with `message_parse`
/// (which goes through the registered seam).
pub(super) async fn message_parse_extract_payload_impl(
    recs: &Records,
    message: &Value,
    message_dict: &Object,
    save_original: bool,
) -> OdooResult<(String, Vec<Value>)> {
    let bytes = message_bytes_of(message)?;
    let parsed = parse_message(&bytes)?;
    let mut attachments: Vec<Value> = Vec::new();
    if save_original {
        // `self._Attachment('original_email.eml', message.as_string(), {})` —
        // the raw source crosses as bytes
        attachments.push(Value::from_vec([
            v!("original_email.eml"),
            Value::binary(bytes),
            Value::Object(Object::new()),
        ]));
    }
    let body = walk_and_extract(&parsed, message_dict, &mut attachments)?;
    // return self._message_parse_extract_payload_postprocess(message, {'body': body, 'attachments': attachments})
    let payload_dict = Value::Object(vals! {
        "body": body,
        "attachments": Value::from_vec(attachments),
    });
    let postprocessed = ret_value(
        recs
            .call("_message_parse_extract_payload_postprocess", &[message.clone(), payload_dict], &Object::new())
            .await?,
        "_message_parse_extract_payload_postprocess",
    )?;
    let postprocessed = Object::from_value(&postprocessed)?;
    let body = postprocessed.get("body").map(Value::to_string).unwrap_or_default();
    let attachments = postprocessed
        .get("attachments")
        .and_then(Value::as_slice)
        .map(<[Value]>::to_vec)
        .unwrap_or_default();
    Ok((body, attachments))
}

/// The raw bytes of a MIME part (`email_part.get_payload()[0]` shapes): a
/// nested message gives its raw message, a container gives its first sub-part,
/// a leaf gives the raw slice of its offsets.
fn raw_bytes_of_part(message: &mail_parser::Message<'_>, part_id: u32) -> Vec<u8> {
    let Some(part) = message.part(part_id) else {
        return Vec::new();
    };
    if let Some(nested) = part.message() {
        return nested.raw_message().to_vec();
    }
    if let Some(first) = part.sub_parts().and_then(|subs| subs.first()) {
        return raw_bytes_of_part(message, *first);
    }
    let raw = message.raw_message();
    let start = (part.raw_header_offset() as usize).min(raw.len());
    let end = (part.raw_end_offset() as usize).min(raw.len()).max(start);
    raw[start..end].to_vec()
}

/// The header blocks of a `message/delivery-status` payload (the Python
/// `dsn_part.get_payload()` list of per-message / per-recipient blocks).
fn delivery_status_blocks(payload: &[u8]) -> Vec<Vec<u8>> {
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    let mut pending_break = false;
    for byte in payload {
        if *byte == b'\n' {
            if pending_break {
                // a blank line ends the current block
                if !current.is_empty() {
                    blocks.push(std::mem::take(&mut current));
                }
                pending_break = false;
                continue;
            }
            pending_break = true;
            current.push(b'\n');
        } else {
            pending_break = false;
            current.push(*byte);
        }
    }
    if !current.iter().all(|b| b.is_ascii_whitespace()) {
        blocks.push(current);
    }
    blocks.retain(|block| !block.iter().all(|b| b.is_ascii_whitespace()));
    blocks
}

method! {
    /// `_message_parse_extract_bounce(self, email_message, message_dict)`
    /// (mail_thread.py:1799): parse email and extract bounce information to be
    /// used in future processing.
    ///
    /// :return: a dict with bounce-related values will be added, containing
    ///   * is_bounce: whether the email is recognized as a bounce email;
    ///   * bounced_email: email that bounced (normalized);
    ///   * bounced_partner: res.partner recordset whose email_normalized =
    ///     bounced_email (crosses the `Value` boundary as its ids);
    ///   * bounced_msg_ids: list of message_ID references (<...@myserver>)
    ///     linked to the email that bounced;
    ///   * bounced_message: if found, mail.message recordset matching
    ///     bounced_msg_ids (crosses as its ids);
    pub async fn _message_parse_extract_bounce(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_message: Value = p.get("email_message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        p.done()?;
        let message_dict = Object::from_value(&message_dict_value)?;
        let values = message_parse_extract_bounce_impl(recs, &email_message, &message_dict).await?;
        Ok(Ret::Value(Value::Object(values)))
    }
}

/// The body of [`_message_parse_extract_bounce`], shared with `message_parse`
/// (which goes through the registered seam).
pub(super) async fn message_parse_extract_bounce_impl(
    recs: &Records,
    email_message: &Value,
    message_dict: &Object,
) -> OdooResult<Object> {
    // Python: `if not isinstance(email_message, EmailMessage): raise TypeError(...)`
    let bytes = match email_message {
        Value::Binary(bytes) => bytes.as_slice().to_vec(),
        Value::Str(text) => text.as_bytes().to_vec(),
        _ => {
            return Err(OdooError::internal(
                "message must be an email.message.EmailMessage at this point",
            ))
        }
    };
    let parsed = parse_message(&bytes)?;

    let is_bounce = ret_value(
        recs
            .call(
                "_detect_is_bounce",
                &[email_message.clone(), Value::Object(message_dict.clone())],
                &Object::new(),
            )
            .await?,
        "_detect_is_bounce",
    )?
    .is_truthy();
    if !is_bounce {
        return Ok(vals! {"is_bounce": false});
    }

    let mut part_ids = Vec::new();
    walk_parts(&parsed, &mut part_ids);
    let part_content_types: Vec<(u32, String)> = part_ids
        .iter()
        .filter_map(|part_id| parsed.part(*part_id).map(|part| (*part_id, part_content_type(part))))
        .collect();
    let mut email_part_id = part_content_types.iter().find(|(_, content_type)| {
        content_type == "message/rfc822" || content_type == "text/rfc822-headers"
    });
    if email_part_id.is_none() {
        // In the case of a bounce message (e.g. bounce message of GMX), the
        // "rfc822" email part might not be always present. In that case we
        // fallback to "multipart/report".
        email_part_id = part_content_types
            .iter()
            .find(|(_, content_type)| content_type == "multipart/report");
    }
    let dsn_part_id = part_content_types
        .iter()
        .find(|(_, content_type)| content_type == "message/delivery-status");

    let mut bounced_email = Value::Bool(false);
    let mut bounced_partner = recs.env().model("res.partner").sudo(true);
    if let Some((dsn_id, _)) = dsn_part_id {
        let dsn_payload = raw_bytes_of_part(&parsed, *dsn_id);
        let blocks = delivery_status_blocks(&dsn_payload);
        if blocks.len() > 1 {
            // `dsn_part.get_payload()[1]`: the per-recipient block
            let dsn = parse_message(&blocks[1])?;
            let final_recipient_data = header_of(&dsn, "Final-Recipient", " ");
            // old servers may hold void or invalid Final-Recipient header
            if !final_recipient_data.is_empty() && final_recipient_data.contains(';') {
                let candidate = final_recipient_data.split_once(';').map(|(_, address)| address.trim());
                bounced_email = match candidate.and_then(|address| odoo_tools::mail::email_normalize(address, true)) {
                    Some(normalized) => v!(normalized.as_str()),
                    None => Value::Bool(false),
                };
            }
            if bounced_email.is_truthy() {
                bounced_partner = recs
                    .env()
                    .model("res.partner")
                    .sudo(true)
                    .search(
                        &v!([v!(["email_normalized", "=", bounced_email.as_str().unwrap_or_default()])]),
                        0,
                        None,
                        None,
                    )
                    .await?;
            }
        }
    }

    let mut bounced_msg_ids = Value::Bool(false);
    let mut bounced_message = recs.env().model("mail.message").sudo(true);
    if let Some((email_id, _)) = email_part_id {
        // `text/rfc822-headers`: convert the message body into a message
        // itself; `message/rfc822` / `multipart/report`: the first payload
        // part — the port carries the payload as its raw bytes
        let email_payload = raw_bytes_of_part(&parsed, *email_id);
        let found = ret_value(
            recs
                .call(
                    "_get_bounced_message_data",
                    &[Value::binary(email_payload), Value::Object(message_dict.clone())],
                    &Object::new(),
                )
                .await?,
            "_get_bounced_message_data",
        )?;
        let found = found
            .as_slice()
            .ok_or_else(|| OdooError::internal("_get_bounced_message_data should return (bounced_message, bounced_msg_ids)"))?
            .to_vec();
        bounced_message = recs.env().model("mail.message").sudo(true).browse(
            db_ids_of_value(found.first().unwrap_or(&Value::Null))
                .into_iter()
                .map(Id::Db)
                .collect::<Vec<_>>(),
        );
        bounced_msg_ids = found.get(1).cloned().unwrap_or(Value::Bool(false));
    }

    if !bounced_message.is_empty() && bounced_partner.is_empty() {
        // if the original recipient was not found,
        // try to find the recipient based on parent <mail.message> notification
        let notification_partners = bounced_message
            .sudo(true)
            .mapped_recs("notification_ids.res_partner_id")
            .await?;
        if notification_partners.len() == 1 {
            bounced_partner = notification_partners.at(0)?;
            bounced_email = bounced_partner.get("email").await?;
        }
    }

    Ok(vals! {
        "bounced_email": bounced_email,
        "bounced_partner": rec_ids_value(&bounced_partner)?,
        "bounced_msg_ids": bounced_msg_ids,
        "bounced_message": rec_ids_value(&bounced_message)?,
        "is_bounce": true,
    })
}

/// The `dateutil.parser.parse(date_hdr, fuzzy=True)` of `message_parse`
/// (mail_thread.py:1954): the RFC 2822 shapes parse with chrono; the
/// mail-parser structured `Date` header is the lenient fallback; the truly
/// unparsable headers fall back on the current date, like the Python
/// `except Exception` branch.
fn parse_date_header(parsed: &mail_parser::Message<'_>, date_hdr: &str) -> Option<chrono::NaiveDateTime> {
    if let Ok(date) = chrono::DateTime::parse_from_rfc2822(date_hdr.trim()) {
        return Some(date.with_timezone(&chrono::Utc).naive_utc());
    }
    // the mail-parser structured header accepts most of the shapes dateutil's
    // fuzzy parser does
    let header = parsed.header("Date")?;
    let date = header.as_datetime()?;
    let timestamp = i64::from(*date);
    chrono::DateTime::from_timestamp(timestamp, 0).map(|date| date.naive_utc())
}

method! {
    /// `message_parse(self, message, save_original=False)` (mail_thread.py:1869):
    /// parses an email.message.Message representing an RFC-2822 email and
    /// returns a generic dict holding the message details.
    ///
    /// Note that partner finding is delegated to a post processing as it is
    /// better done using gateway record as context e.g. to check for
    /// followers, ... see '_message_parse_post_process'.
    ///
    /// :param message: email to parse (the raw RFC 2822 bytes in the port)
    /// :param bool save_original: whether the returned dict should include an
    ///     ``original`` attachment containing the source of the message
    /// :return: A dict with the message_id / subject / email_from / to / cc /
    ///     recipients / recipients_cc / body / references / in_reply_to /
    ///     is_bounce / parent_id / is_internal / date / attachments keys
    pub async fn message_parse(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        let save_original: bool = p.get("save_original", false)?;
        p.done()?;

        let bytes = message_bytes_of(&message)?;
        let parsed = parse_message(&bytes)?;
        let mut msg_dict = Object::new();
        msg_dict.insert("message_type".to_string(), v!("email"));

        let mut message_id = header_of(&parsed, "Message-Id", " ");
        if message_id.is_empty() {
            // Very unusual situation, be we should be fault-tolerant here
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs_f64())
                .unwrap_or(0.0);
            message_id = format!("<{now}@localhost>");
            log::debug!(
                target: "odoo.addons.mail.models.mail_thread",
                "Parsing Message without message-id, generating a random one: {message_id}",
            );
        }
        msg_dict.insert("message_id".to_string(), v!(message_id.trim()));

        if !header_of(&parsed, "Subject", " ").is_empty() {
            msg_dict.insert("subject".to_string(), v!(header_of(&parsed, "Subject", " ")));
        }

        let email_from = header_of(&parsed, "From", ",");
        let email_from_list = odoo_tools::mail::email_split_and_format(&email_from);
        let email_from_value = email_from_list
            .first()
            .cloned()
            .unwrap_or_else(|| email_from.clone());
        msg_dict.insert("email_from".to_string(), v!(email_from_value.as_str()));
        msg_dict.insert("from".to_string(), v!(email_from_value.as_str())); // compatibility for message_new
        // Delivered-To is a safe bet in most modern MTAs, but we have to fallback on To + Cc values
        // for all the odd MTAs out there, as there is no standard header for the envelope's `rcpt_to` value.
        // We support Ccs but Delivered-To is interpreted as "To" recipients unless present in the Cc/Resent-Cc headers.
        let header_emails = |header: &str| -> Vec<String> {
            odoo_tools::mail::email_split_and_format(&header_of(&parsed, header, ","))
        };
        let (recipients, recipients_cc, email_to_list, email_cc_list) = recipient_sets(
            header_emails("Delivered-To"),
            header_emails("To"),
            header_emails("Resent-To"),
            header_emails("Cc"),
            header_emails("Resent-Cc"),
        );
        msg_dict.insert("recipients".to_string(), v!(recipients.join(",")));
        msg_dict.insert("recipients_cc".to_string(), v!(recipients_cc.join(",")));
        msg_dict.insert("to".to_string(), v!(email_to_list.join(",")));
        msg_dict.insert("cc".to_string(), v!(email_cc_list.join(",")));
        // filtered to / cc, excluding aliases
        let recipients_normalized_all = odoo_tools::mail::email_normalize_all(&format!(
            "{},{}",
            msg_dict.get("to").map(Value::to_string).unwrap_or_default(),
            msg_dict.get("cc").map(Value::to_string).unwrap_or_default(),
        ));
        let alias_emails_value = ret_value(
            recs
                .env()
                .model("mail.alias.domain")
                .sudo(true)
                .call("_find_aliases", &[Value::from_vec(recipients_normalized_all)], &Object::new())
                .await?,
            "mail.alias.domain._find_aliases",
        )?;
        let alias_emails: Vec<String> = alias_emails_value
            .as_slice()
            .unwrap_or_default()
            .iter()
            .map(Value::to_string)
            .collect();
        let not_an_alias = |email: &String| -> bool {
            match odoo_tools::mail::email_normalize(email, true) {
                Some(normalized) => !alias_emails.iter().any(|alias| alias == &normalized),
                None => true,
            }
        };
        msg_dict.insert(
            "cc_filtered".to_string(),
            v!(email_cc_list.iter().filter(|cc| not_an_alias(cc)).cloned().collect::<Vec<_>>().join(",")),
        );
        msg_dict.insert(
            "to_filtered".to_string(),
            v!(email_to_list.iter().filter(|to| not_an_alias(to)).cloned().collect::<Vec<_>>().join(",")),
        );

        // compute references to find if email_message is a reply to an existing thread
        msg_dict.insert("references".to_string(), v!(header_of(&parsed, "References", " ")));
        msg_dict.insert(
            "in_reply_to".to_string(),
            v!(header_of(&parsed, "In-Reply-To", " ").trim().to_string()),
        );

        if !header_of(&parsed, "Date", " ").is_empty() {
            let date_hdr = header_of(&parsed, "Date", " ");
            let stored_date = match parse_date_header(&parsed, &date_hdr) {
                Some(stored_date) => stored_date,
                None => {
                    log::info!(
                        target: "odoo.addons.mail.models.mail_thread",
                        "Failed to parse Date header {:?} in incoming mail with message-id {:?}, assuming current date/time.",
                        date_hdr,
                        message_id,
                    );
                    chrono::Local::now().naive_local()
                }
            };
            msg_dict.insert(
                "date".to_string(),
                v!(stored_date.format("%Y-%m-%d %H:%M:%S").to_string()),
            );
        }

        // msg_dict.update(self._message_parse_extract_from_parent(self._get_parent_message(msg_dict)))
        let parent = match recs.call("_get_parent_message", &[Value::Object(msg_dict.clone())], &Object::new()).await? {
            Ret::Records(parent) => parent,
            _ => recs.env().model("mail.message"),
        };
        let from_parent = ret_value(
            recs.call("_message_parse_extract_from_parent", &[rec_ids_value(&parent)?], &Object::new()).await?,
            "_message_parse_extract_from_parent",
        )?;
        for (key, value) in Object::from_value(&from_parent)? {
            msg_dict.insert(key, value);
        }
        // msg_dict.update(self._message_parse_extract_bounce(message, msg_dict))
        let bounce = ret_value(
            recs.call(
                "_message_parse_extract_bounce",
                &[message.clone(), Value::Object(msg_dict.clone())],
                &Object::new(),
            )
            .await?,
            "_message_parse_extract_bounce",
        )?;
        for (key, value) in Object::from_value(&bounce)? {
            msg_dict.insert(key, value);
        }
        // msg_dict.update(self._message_parse_extract_payload(message, msg_dict, save_original=save_original))
        let payload = ret_value(
            recs.call(
                "_message_parse_extract_payload",
                &[message.clone(), Value::Object(msg_dict.clone())],
                &vals! {"save_original": save_original},
            )
            .await?,
            "_message_parse_extract_payload",
        )?;
        for (key, value) in Object::from_value(&payload)? {
            msg_dict.insert(key, value);
        }
        Ok(Ret::Value(Value::Object(msg_dict)))
    }
}

method! {
    /// `_message_parse_extract_from_parent(self, parent_message)`
    /// (mail_thread.py:1974): derive message values from the parent. The
    /// parent crosses the `Value` boundary as its ids (a falsy value: no
    /// parent).
    pub async fn _message_parse_extract_from_parent(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let parent_value: Value = p.get("parent_message", Value::Null)?;
        p.done()?;
        let _ = recs;
        let parent = recs.env().model("mail.message").browse(
            db_ids_of_value(&parent_value).into_iter().map(Id::Db).collect::<Vec<_>>(),
        );
        if !parent.is_empty() {
            let subtype_id = parent.recs("subtype_id").await?;
            let parent_is_internal = !subtype_id.is_empty() && subtype_id.get("internal").await?.is_truthy();
            let parent_is_auto_comment =
                parent.get("message_type").await?.to_string() == "auto_comment";
            return Ok(Ret::Value(Value::Object(vals! {
                "parent_id": db_id(&parent.id()?)?,
                "is_internal": parent_is_internal && !parent_is_auto_comment,
            })));
        }
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

method! {
    /// `_message_parse_post_process(self, message, message_dict, routes)`
    /// (mail_thread.py:1985): parse and process incoming email values that are
    /// better computed based on record we are about to create or update. This
    /// refers to message author, recipients, recipients_cc which can be
    /// preferentially found in document followers when possible. The routes
    /// are the `(model, thread_id, custom_values, user_id, alias)` tuples of
    /// the gateway; the alias crosses as its id.
    pub async fn _message_parse_post_process(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _message: Value = p.get("message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        let routes_value: Value = p.get("routes", Value::Null)?;
        p.done()?;
        let message_dict = Object::from_value(&message_dict_value)?;
        let mut values = Object::new();
        values.insert(
            "author_id".to_string(),
            message_dict.get("author_id").cloned().unwrap_or(Value::Null),
        );
        values.insert(
            "partner_ids".to_string(),
            message_dict.get("partner_ids").cloned().unwrap_or(Value::Null),
        );
        values.insert(
            "partner_cc_ids".to_string(),
            message_dict.get("partner_cc_ids").cloned().unwrap_or(Value::Null),
        );
        for route in routes_value.as_slice().unwrap_or_default() {
            let items = route
                .as_slice()
                .ok_or_else(|| OdooError::internal("a gateway route should be a (model, thread_id, custom_values, user_id, alias) tuple"))?;
            let model = items.first().map(Value::to_string).unwrap_or_default();
            let thread_id = items.get(1).and_then(Value::as_i64).filter(|id| *id != 0);
            let alias_id = items.get(4).and_then(Value::as_i64).filter(|id| *id != 0);
            let mut link_doc = match thread_id {
                Some(thread_id) => recs.env().model(&model).browse(Id::Db(thread_id)),
                None => recs.env().model(&model),
            };
            let alias = match alias_id {
                Some(alias_id) => recs.env().model("mail.alias").browse(Id::Db(alias_id)),
                None => recs.env().model("mail.alias"),
            };
            if link_doc.is_empty()
                && !alias.is_empty()
                && !alias.recs("alias_parent_model_id").await?.is_empty()
                && alias.get("alias_parent_thread_id").await?.as_i64().is_some()
            {
                link_doc = recs
                    .env()
                    .model(&alias.recs("alias_parent_model_id").await?.get("model").await?.to_string())
                    .browse(Id::Db(alias.get("alias_parent_thread_id").await?.as_i64().unwrap()));
            }
            // link_doc if link_doc and hasattr(link_doc, '_partner_find_from_emails_single') else self.env['mail.thread']
            let link_doc = if !link_doc.is_empty() && has_method(&link_doc, "_partner_find_from_emails_single") {
                link_doc
            } else {
                recs.env().model("mail.thread")
            };

            let email_from = message_dict.get("email_from").map(Value::to_string).unwrap_or_default();
            let author_missing = values
                .get("author_id")
                .map(|author| !author.is_truthy())
                .unwrap_or(true);
            if author_missing && !email_from.is_empty() {
                let author = match link_doc
                    .call(
                        "_partner_find_from_emails_single",
                        &[v!([v!(email_from.as_str())])],
                        &vals! {"no_create": v!(true)},
                    )
                    .await?
                {
                    Ret::Records(author) => author,
                    _ => return Err(OdooError::internal("_partner_find_from_emails_single did not return records")),
                };
                if !author.is_empty() {
                    values.insert("author_id".to_string(), v!(db_id(&author.id()?)?));
                }
            }
            let recipients = message_dict.get("recipients").map(Value::to_string).unwrap_or_default();
            let partner_ids = match link_doc
                .call(
                    "_partner_find_from_emails_single",
                    &[v!([Value::from_vec(
                        odoo_tools::mail::email_split(&recipients).into_iter().map(|email| v!(email.as_str())).collect::<Vec<_>>()
                    )])],
                    &vals! {"no_create": v!(true)},
                )
                .await?
            {
                Ret::Records(partners) => partners,
                _ => return Err(OdooError::internal("_partner_find_from_emails_single did not return records")),
            };
            let partner_ids_value = rec_ids_value(&partner_ids)?;
            if !values.get("partner_ids").is_some_and(Value::is_truthy) {
                values.insert("partner_ids".to_string(), partner_ids_value.clone());
            }
            if !values.get("partner_cc_ids").is_some_and(Value::is_truthy) {
                let recipients_cc = message_dict.get("recipients_cc").map(Value::to_string).unwrap_or_default();
                let partner_cc_ids = match link_doc
                    .call(
                        "_partner_find_from_emails_single",
                        &[v!([Value::from_vec(
                            odoo_tools::mail::email_split(&recipients_cc).into_iter().map(|email| v!(email.as_str())).collect::<Vec<_>>()
                        )])],
                        &vals! {"no_create": v!(true)},
                    )
                    .await?
                {
                    Ret::Records(partners) => partners,
                    _ => return Err(OdooError::internal("_partner_find_from_emails_single did not return records")),
                };
                // `list(set(partner_cc_ids) - set(partner_ids))` — the ids the
                // cc lookup found, minus the ones already in partner_ids
                let to_ids: Vec<i64> = partner_ids.int_ids()?;
                let cc_ids: Vec<i64> = partner_cc_ids
                    .int_ids()?
                    .into_iter()
                    .filter(|id| !to_ids.contains(id))
                    .collect();
                values.insert(
                    "partner_cc_ids".to_string(),
                    Value::from_vec(cc_ids.into_iter().map(Value::Int).collect::<Vec<_>>()),
                );
            }
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

method! {
    /// `_get_bounced_message_data(self, message, message_dict)`
    /// (mail_thread.py:2015): find the original <mail.message> and the bounced
    /// email references based on an incoming email.
    ///
    /// :return: the <mail.message> (or empty recordset if nothing has been
    ///     found) and the list of references ids used to find the bounced mail
    ///     message, as the `[ids, references]` array crossing the `Value`
    ///     boundary.
    pub async fn _get_bounced_message_data(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        p.done()?;
        let message_dict = Object::from_value(&message_dict_value)?;
        let bytes = message_bytes_of(&message_value)?;
        let parsed = parse_message(&bytes)?;

        let mut reference_ids: Vec<String> = Vec::new();
        for header in ["Message-Id", "X-Microsoft-Original-Message-ID"] {
            let value = header_of(&parsed, header, " ");
            for reference in odoo_tools::mail::unfold_references(&value) {
                reference_ids.push(reference.trim().to_string());
            }
        }

        if !reference_ids.is_empty() {
            let bounced_message = recs.env().model("mail.message").search(
                &v!([v!(["message_id", "in", reference_ids.iter().map(String::as_str).collect::<Vec<_>>()])]),
                0,
                Some(1),
                Some("create_date DESC, id DESC"),
            )
            .await?;
            if !bounced_message.is_empty() {
                return Ok(Ret::Value(Value::from_vec([rec_ids_value(&bounced_message)?, Value::from_vec(
                    reference_ids.into_iter().map(|reference| v!(reference.as_str())).collect::<Vec<_>>(),
                )])));
            }
        }

        let in_reply_to = message_dict.get("in_reply_to").map(Value::to_string).unwrap_or_default();
        for reference in odoo_tools::mail::unfold_references(&in_reply_to) {
            reference_ids.push(reference);
        }
        let references = message_dict.get("references").map(Value::to_string).unwrap_or_default();
        for reference in odoo_tools::mail::unfold_references(&references) {
            reference_ids.push(reference.trim().to_string());
        }

        let parent_id = message_dict.get("parent_id").and_then(Value::as_i64).filter(|id| *id != 0);
        if let Some(parent_id) = parent_id {
            // Parent based on References, In-Reply-To, etc
            // has already been searched (see @_get_parent_message)
            let bounced_message = recs.env().model("mail.message").browse(Id::Db(parent_id));
            return Ok(Ret::Value(Value::from_vec([rec_ids_value(&bounced_message)?, Value::from_vec(
                reference_ids.into_iter().map(|reference| v!(reference.as_str())).collect::<Vec<_>>(),
            )])));
        }

        let bounced_message = recs.env().model("mail.message");
        Ok(Ret::Value(Value::from_vec([rec_ids_value(&bounced_message)?, Value::from_vec(
            reference_ids.into_iter().map(|reference| v!(reference.as_str())).collect::<Vec<_>>(),
        )])))
    }
}

method! {
    /// `_get_parent_message(self, msg_dict)` (mail_thread.py:2052): find the
    /// <mail.message> which is the parent of the given email.
    ///
    /// :return: The <mail.message> or None if nothing has been found
    ///     (`Ret::None` in the port).
    pub async fn _get_parent_message(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let msg_dict_value: Value = p.get("msg_dict", Value::Null)?;
        p.done()?;
        let msg_dict = Object::from_value(&msg_dict_value)?;
        let in_reply_to = msg_dict.get("in_reply_to").map(Value::to_string).unwrap_or_default();
        if !in_reply_to.is_empty() {
            let parent = recs.env().model("mail.message").search(
                &v!([v!(["message_id", "=", in_reply_to.as_str()])]),
                0,
                Some(1),
                Some("id DESC"),
            )
            .await?;
            if !parent.is_empty() {
                return Ok(Ret::Records(parent));
            }
        }

        let references = msg_dict.get("references").map(Value::to_string).unwrap_or_default();
        let mut msg_references: Vec<String> = odoo_tools::mail::unfold_references(&references)
            .into_iter()
            .map(|reference| reference.trim().to_string())
            .collect();
        if !msg_references.is_empty() {
            // avoid creating a gigantic query by limiting the number of references taken into account.
            // newer msg_ids are *appended* to References as per RFC5322 §3.6.4, so we should generally
            // find a match just with the last entry (equal to `In-Reply-To`). 32 refs seems large enough,
            // we've seen performance degrade with 100+ refs.
            let start = msg_references.len().saturating_sub(32);
            msg_references = msg_references.split_off(start);
            let parent = recs.env().model("mail.message").search(
                &v!([v!(["message_id", "in", msg_references.iter().map(String::as_str).collect::<Vec<_>>()])]),
                0,
                Some(1),
                Some("id DESC"),
            )
            .await?;
            if !parent.is_empty() {
                return Ok(Ret::Records(parent));
            }
        }

        Ok(Ret::None)
    }
}
