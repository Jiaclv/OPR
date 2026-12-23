//! Tests of the `mail_thread.py:1578-3041` port (unit mail-mdl-mail_thread_3).

use super::*;

#[test]
fn test_defs_registers_the_extension() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    let meta = defs[0].meta();
    // `_inherit = 'mail.thread'`, no `_name`: a pure extension
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
    // the fields belong to the defining unit
    assert!(defs[0].fields().is_empty());
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = MailThreadMethods.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "message_new",
            "message_update",
            "_message_receive_bounce",
            "_message_reset_bounce",
            "_message_parse_extract_payload_postprocess",
            "_message_parse_extract_payload",
            "_message_parse_extract_bounce",
            "message_parse",
            "_message_parse_extract_from_parent",
            "_message_parse_post_process",
            "_get_bounced_message_data",
            "_get_parent_message",
            "_partner_find_from_emails_single",
            "_partner_find_from_emails",
            "_mail_find_user_for_gateway",
            "_mail_find_partner_from_emails",
            "_get_customer_information",
            "message_post",
            "_message_post_after_hook",
            "_message_mail_after_hook",
            "_process_attachments_for_post",
            "_create_attachments_for_post",
            "_process_attachments_for_template_post",
            "message_mail_with_source",
            "message_post_with_source",
            "message_notify",
            "_message_log_with_view",
            "_message_log",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("message_new").model);
    assert!(flags_of("message_parse").model);
    assert!(flags_of("_mail_find_partner_from_emails").model);
    // no decorator on the other methods
    assert!(!flags_of("message_update").model);
    assert!(!flags_of("message_post").model);
    assert!(!flags_of("message_notify").model);
    assert!(!flags_of("_message_log").model);
    assert!(!flags_of("_message_parse_extract_payload").model);
}

// ---------------------------------------------------------------------------
// Pure-logic tests: the payload postprocessing and the MIME walk.
// ---------------------------------------------------------------------------

#[test]
fn test_extract_payload_postprocess_removes_notifications() {
    // mail_thread.py:1674-1690 — the o_mail_notification nodes are removed
    let body = "<div><p>Hello</p><p class=\"o_mail_notification\">-- <br/>Sent by Odoo</p></div>";
    let (body, attachments) =
        parse::message_parse_extract_payload_postprocess_impl(body, &[]).unwrap();
    assert!(body.contains("<p>Hello</p>"), "{body}");
    assert!(!body.contains("o_mail_notification"), "{body}");
    assert!(!body.contains("Sent by Odoo"), "{body}");
    assert!(attachments.is_empty());
}

#[test]
fn test_extract_payload_postprocess_resolves_cids() {
    // mail_thread.py:1679-1684 — an img with a cid src gets data-filename
    let body = "<div><img src=\"cid:image001\"></div>";
    let attachments = vec![Value::from_vec([
        v!("image001.png"),
        Value::binary(b"data"),
        Value::Object(vals! {"cid": "image001"}),
    ])];
    let (body, attachments) =
        parse::message_parse_extract_payload_postprocess_impl(body, &attachments).unwrap();
    assert!(body.contains("data-filename=\"image001.png\""), "{body}");
    // untouched otherwise
    assert!(body.contains("src=\"cid:image001\""), "{body}");
    assert_eq!(attachments.len(), 1);
}

#[test]
fn test_extract_payload_postprocess_keeps_plain_bodies() {
    let (body, _attachments) =
        parse::message_parse_extract_payload_postprocess_impl("<div>body</div>", &[]).unwrap();
    assert_eq!(body, "<div>body</div>");
    // an empty body is returned unchanged
    let (body, _attachments) =
        parse::message_parse_extract_payload_postprocess_impl("   \n  ", &[]).unwrap();
    assert_eq!(body, "   \n  ");
}

#[test]
fn test_walk_and_extract_mixed_message() {
    // a multipart/mixed message with a text/plain body and an attachment
    let raw: &[u8] = b"Message-Id: <msg-1@example.com>\r\n\
        Content-Type: multipart/mixed; boundary=\"BOUND\"\r\n\
        \r\n\
        --BOUND\r\n\
        Content-Type: text/plain; charset=utf-8\r\n\
        \r\n\
        hello\r\n\
        --BOUND\r\n\
        Content-Type: application/octet-stream; name=\"a.bin\"\r\n\
        Content-Disposition: attachment; filename=\"a.bin\"\r\n\
        \r\n\
        DATA\r\n\
        --BOUND--\r\n";
    let parsed = shared::parse_message(raw).unwrap();
    let mut attachments = Vec::new();
    let body =
        parse::walk_and_extract(&parsed, &Object::new(), &mut attachments).unwrap();
    // 2) text/plain -> <pre/> (append_content_to_html adds line breaks)
    assert_eq!(body, "\n<pre>hello</pre>\n");
    // 1) explicit attachment
    assert_eq!(attachments.len(), 1);
    let items = attachments[0].as_slice().unwrap();
    assert_eq!(items[0], v!("a.bin"));
    assert_eq!(items[1].as_binary(), Some(&b"DATA"[..]));
    assert!(items[2].get("cid").is_none());
}

#[test]
fn test_walk_and_extract_alternative_prefers_html() {
    // a multipart/alternative keeps only the html part (mail_thread.py:1784)
    let raw: &[u8] = b"Content-Type: multipart/alternative; boundary=\"BOUND\"\r\n\
        \r\n\
        --BOUND\r\n\
        Content-Type: text/plain\r\n\
        \r\n\
        plain text\r\n\
        --BOUND\r\n\
        Content-Type: text/html\r\n\
        \r\n\
        <b>rich text</b>\r\n\
        --BOUND--\r\n";
    let parsed = shared::parse_message(raw).unwrap();
    let mut attachments = Vec::new();
    let body =
        parse::walk_and_extract(&parsed, &Object::new(), &mut attachments).unwrap();
    assert!(body.contains("rich text"), "{body}");
    assert!(!body.contains("plain text"), "{body}");
    assert!(attachments.is_empty());
}

#[test]
fn test_walk_and_extract_text_only_message() {
    // a non-multipart text/plain message wraps its content in <pre/>
    let raw: &[u8] = b"Content-Type: text/plain; charset=utf-8\r\n\
        \r\n\
        just text\r\n";
    let parsed = shared::parse_message(raw).unwrap();
    let mut attachments = Vec::new();
    let body =
        parse::walk_and_extract(&parsed, &Object::new(), &mut attachments).unwrap();
    // the payload of a root message keeps its final CRLF, like the Python
    // `get_content()`
    assert_eq!(body, "\n<pre>just text\r\n</pre>\n");
}

#[test]
fn test_walk_and_extract_inline_cid_attachment() {
    // 0) inline attachments carry the cid in their info dict
    let raw: &[u8] = b"Content-Type: multipart/mixed; boundary=\"BOUND\"\r\n\
        \r\n\
        --BOUND\r\n\
        Content-Type: text/plain\r\n\
        \r\n\
        body\r\n\
        --BOUND\r\n\
        Content-Type: image/png; name=\"logo.png\"\r\n\
        Content-Disposition: inline; filename=\"logo.png\"\r\n\
        Content-Id: <logo-cid@example.com>\r\n\
        \r\n\
        PNGDATA\r\n\
        --BOUND--\r\n";
    let parsed = shared::parse_message(raw).unwrap();
    let mut attachments = Vec::new();
    let _body =
        parse::walk_and_extract(&parsed, &Object::new(), &mut attachments).unwrap();
    assert_eq!(attachments.len(), 1);
    let items = attachments[0].as_slice().unwrap();
    assert_eq!(items[0], v!("logo.png"));
    // `part.get('content-id').strip('><')`
    assert_eq!(items[2].get("cid"), Some(&v!("logo-cid@example.com")));
}

#[test]
fn test_walk_and_extract_bounce_stops_at_first_body() {
    // a bounce email keeps only the first body (mail_thread.py:1719-1723)
    let raw: &[u8] = b"Content-Type: multipart/mixed; boundary=\"BOUND\"\r\n\
        \r\n\
        --BOUND\r\n\
        Content-Type: text/plain\r\n\
        \r\n\
        first\r\n\
        --BOUND\r\n\
        Content-Type: text/plain\r\n\
        \r\n\
        second\r\n\
        --BOUND--\r\n";
    let parsed = shared::parse_message(raw).unwrap();
    let mut attachments = Vec::new();
    let message_dict = vals! {"is_bounce": true};
    let body =
        parse::walk_and_extract(&parsed, &message_dict, &mut attachments).unwrap();
    assert_eq!(body, "\n<pre>first</pre>\n");
}
