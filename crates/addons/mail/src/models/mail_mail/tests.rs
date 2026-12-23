//! Tests of unit mail-mdl-mail_mail: the registration tables of the
//! `mail.mail` model and the pure helpers of `mail_mail.py` (the ports of the
//! Python doctests / testable shapes). The record-driven paths need a
//! database and are not exercised here (see the status file).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{MethodCtx, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass};
use odoo_orm::registry::Registry;

use odoo_orm::environments::Environment;
use super::outgoing;
use super::queue;
use super::*;

/// A bare `mail.mail` class over a null-cursor environment (no database: the
/// queries succeed and return no rows).
fn test_recs() -> Records {
    let mut registry = Registry::init("mail_mail_tests", Vec::new());
    let mut class = ModelClass::new("mail.mail", MailMail.meta());
    for field in MailMail.fields() {
        class.fields.insert(field.name.clone(), field);
    }
    registry.set_model("mail.mail", Arc::new(class));
    Environment::null_cursor(Arc::new(registry)).model("mail.mail")
}

/// The `MethodFn` of a registered method of the model.
fn method_fn(name: &str) -> odoo_orm::method::MethodFn {
    MailMail
        .methods()
        .into_iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("method {name} not registered"))
        .func
}

/// Invoke a registered method with no `super()` in its chain.
async fn call_method(
    recs: &Records,
    name: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Ret> {
    let func = method_fn(name);
    func(
        recs,
        args,
        kwargs,
        &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0),
    )
    .await
}

#[test]
fn test_meta_describes_the_python_class() {
    let meta = MailMail.meta();
    assert_eq!(MailMail.module(), "mail");
    // `_name = 'mail.mail'`, `_description = 'Outgoing Mail'`
    assert_eq!(meta.name.as_deref(), Some("mail.mail"));
    assert_eq!(meta.description.as_deref(), Some("Outgoing Mail"));
    // `_inherits = {'mail.message': 'mail_message_id'}`
    assert_eq!(
        meta.inherits,
        vec![("mail.message".to_string(), "mail_message_id".to_string())]
    );
    // `_order = 'id desc'`, `_rec_name = 'subject'`
    assert_eq!(meta.order.as_deref(), Some("id desc"));
    assert_eq!(meta.rec_name.as_deref(), Some("subject"));
    // `_check_inherits_access = False` — no ModelMeta slot (status file)
    assert!(!MailMail::CHECK_INHERITS_ACCESS);
}

#[test]
fn test_fields_match_the_python_definitions() {
    let fields = MailMail.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "mail_message_id",
            "mail_message_id_int",
            "message_type",
            "body_html",
            "body_content",
            "references",
            "headers",
            "restricted_attachment_count",
            "unrestricted_attachment_ids",
            "is_notification",
            "email_to",
            "email_cc",
            "recipient_ids",
            "recipient_cc_ids",
            "state",
            "failure_type",
            "failure_reason",
            "auto_delete",
            "scheduled_date",
            "fetchmail_server_id",
        ]
    );
    let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    // mail_message_id: Many2one('mail.message', required, cascade, index, bypass_search_access)
    let message_id = field("mail_message_id");
    assert_eq!(message_id.comodel(), Some("mail.message"));
    assert_eq!(message_id.required, Some(true));
    let odoo_orm::fields::FieldArgs::Many2one { ondelete, bypass_search_access, .. } = &message_id.args
    else {
        panic!("mail_message_id is a many2one");
    };
    assert_eq!(ondelete.as_deref(), Some("cascade"));
    assert_eq!(*bypass_search_access, Some(true));
    assert_eq!(message_id.index, Some(odoo_orm::fields::IndexSpec::BTree));
    // mail_message_id_int: compute_sudo=True
    let message_id_int = field("mail_message_id_int");
    assert_eq!(message_id_int.compute_sudo, Some(true));
    // message_type: related to mail.message.message_type, default 'email_outgoing'
    let message_type = field("message_type");
    assert_eq!(message_type.related.as_deref(), Some("mail_message_id.message_type"));
    assert!(matches!(
        message_type.default,
        Some(odoo_orm::fields::MethodSpec::Static(ref v)) if *v == v!("email_outgoing")
    ));
    // body_content: Html(sanitize=True, compute, search)
    let body_content = field("body_content");
    let odoo_orm::fields::FieldArgs::Html { sanitize, .. } = &body_content.args else {
        panic!("body_content is an html field");
    };
    assert_eq!(*sanitize, Some(odoo_orm::fields::SanitizeSpec::Bool(true)));
    assert_eq!(
        body_content.compute.as_ref().and_then(|c| c.as_name()),
        Some("_compute_body_content")
    );
    assert_eq!(
        body_content.search.as_ref().and_then(|s| s.as_name()),
        Some("_search_body_content")
    );
    // headers / failure_reason: copy=False
    assert_eq!(field("headers").copy, Some(false));
    let failure_reason = field("failure_reason");
    assert_eq!(failure_reason.copy, Some(false));
    assert_eq!(failure_reason.readonly, Some(true));
    // recipient_ids / recipient_cc_ids: inactive partners stay visible
    let recipient_ids = field("recipient_ids");
    assert_eq!(recipient_ids.comodel(), Some("res.partner"));
    let odoo_orm::fields::FieldArgs::Many2many { context, .. } = &recipient_ids.args else {
        panic!("recipient_ids is a many2many");
    };
    assert!(context.as_ref().is_some_and(|c| c.get("active_test").is_some_and(|v| !v.is_truthy())));
    let recipient_cc_ids = field("recipient_cc_ids");
    let odoo_orm::fields::FieldArgs::Many2many { relation, .. } = &recipient_cc_ids.args else {
        panic!("recipient_cc_ids is a many2many");
    };
    assert_eq!(relation.as_deref(), Some("mail_mail_res_partner_cc_rel"));
    // state: readonly, not copied, default 'outgoing'
    let state = field("state");
    assert_eq!(state.readonly, Some(true));
    assert_eq!(state.copy, Some(false));
    assert!(matches!(
        state.default,
        Some(odoo_orm::fields::MethodSpec::Static(ref v)) if *v == v!("outgoing")
    ));
    // fetchmail_server_id: index='btree_not_null'
    let fetchmail_server_id = field("fetchmail_server_id");
    assert_eq!(fetchmail_server_id.comodel(), Some("fetchmail.server"));
    assert_eq!(fetchmail_server_id.index, Some(odoo_orm::fields::IndexSpec::BTreeNotNull));
    // the selection tables keep the Python values
    assert_eq!(MESSAGE_TYPE_SELECTION.len(), 8);
    assert_eq!(
        MESSAGE_TYPE_SELECTION.iter().map(|(v, _)| *v).collect::<Vec<_>>(),
        vec![
            "email", "comment", "email_outgoing", "notification", "auto_comment", "out_of_office",
            "user_notification", "tracking",
        ]
    );
    assert_eq!(
        STATE_SELECTION.iter().map(|(v, _)| *v).collect::<Vec<_>>(),
        vec!["outgoing", "sent", "received", "exception", "cancel"]
    );
    assert_eq!(
        FAILURE_TYPE_SELECTION.iter().map(|(v, _)| *v).collect::<Vec<_>>(),
        vec![
            "unknown", "mail_spam", "mail_email_invalid", "mail_email_missing", "mail_from_invalid",
            "mail_from_missing", "mail_smtp", "mail_bl", "mail_optout", "mail_dup",
        ]
    );
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = MailMail.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_access_domain",
            "default_get",
            "_post_model_setup__",
            "_check_mail_server_id",
            "_compute_body_content",
            "_compute_mail_message_id_int",
            "_compute_restricted_attachments",
            "_inverse_unrestricted_attachment_ids",
            "_search_body_content",
            "create",
            "write",
            "unlink",
            "_gc_canceled_mail_mail",
            "action_retry",
            "action_open_document",
            "mark_outgoing",
            "cancel",
            "process_email_queue",
            "_postprocess_sent_message",
            "_parse_scheduled_datetime",
            "_estimate_email_size",
            "_filter_mail_mail_servers",
            "_prepare_outgoing_body",
            "_transform_mention_links_for_email",
            "_personalize_outgoing_body",
            "_prepare_outgoing_list",
            "_split_by_mail_configuration",
            "_split_by_delayed_batch",
            "send_after_commit",
            "send",
            "action_send_and_close",
            "_send",
            "_get_notification_values",
            "_get_notification_status",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("default_get").model);
    assert!(flags_of("process_email_queue").model);
    assert!(flags_of("_estimate_email_size").model);
    // @api.model_create_multi
    assert!(flags_of("create").create_multi);
    // @api.autovacuum
    assert!(flags_of("_gc_canceled_mail_mail").autovacuum);
    // @api.constrains('mail_message_id', 'mail_server_id')
    assert_eq!(
        flags_of("_check_mail_server_id").constrains,
        vec!["mail_message_id", "mail_server_id"]
    );
    // @api.depends('attachment_ids')
    assert_eq!(flags_of("_compute_restricted_attachments").depends, vec!["attachment_ids"]);
}

#[test]
fn test_defs_lists_mail_mail() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].meta().name.as_deref(), Some("mail.mail"));
}

#[test]
fn test_unfollow_regex_strips_the_span() {
    // `<span id="mail_unfollow">...</span>` (no t-if)
    let body = r#"<div><span id="mail_unfollow" style="color:red">Unfollow</span><p>keep</p></div>"#;
    assert_eq!(
        UNFOLLOW_REGEX.replace_all(body, "").into_owned(),
        "<div><p>keep</p></div>"
    );
    // `<span t-if="show_unfollow" id="mail_unfollow">...</span>`
    let body = r#"<span t-if="show_unfollow" id="mail_unfollow">x</span>tail"#;
    assert_eq!(UNFOLLOW_REGEX.replace_all(body, "").into_owned(), "tail");
    // DOTALL: the span body may span lines
    let body = "<span id=\"mail_unfollow\">a\nb</span>after";
    assert_eq!(UNFOLLOW_REGEX.replace_all(body, "").into_owned(), "after");
    // other spans stay
    let body = r#"<span id="mail_follow">keep</span>"#;
    assert_eq!(UNFOLLOW_REGEX.replace_all(body, "").into_owned(), body);
}

#[test]
fn test_parse_scheduled_datetime_shapes() {
    // a datetime value: microseconds are dropped (replace(microsecond=0))
    let naive = chrono::NaiveDateTime::parse_from_str("2024-05-06 07:08:09.123456", "%Y-%m-%d %H:%M:%S%.f").unwrap();
    let parsed = queue::parse_scheduled_datetime_impl(&Value::Datetime(naive)).unwrap();
    assert_eq!(
        parsed,
        chrono::NaiveDateTime::parse_from_str("2024-05-06 07:08:09", "%Y-%m-%d %H:%M:%S").ok()
    );
    // a date value: combined with time.min
    let date = chrono::NaiveDate::from_ymd_opt(2024, 5, 6).unwrap();
    assert_eq!(
        queue::parse_scheduled_datetime_impl(&Value::Date(date)).unwrap(),
        chrono::NaiveDateTime::parse_from_str("2024-05-06 00:00:00", "%Y-%m-%d %H:%M:%S").ok()
    );
    // a server-format string
    assert_eq!(
        queue::parse_scheduled_datetime_impl(&v!("2024-05-06 07:08:09")).unwrap(),
        chrono::NaiveDateTime::parse_from_str("2024-05-06 07:08:09", "%Y-%m-%d %H:%M:%S").ok()
    );
    // an aware string reads as its UTC equivalent (astimezone(UTC))
    let parsed = queue::parse_scheduled_datetime_impl(&v!("2024-05-06T09:08:09+02:00")).unwrap();
    assert_eq!(
        parsed,
        chrono::NaiveDateTime::parse_from_str("2024-05-06 07:08:09", "%Y-%m-%d %H:%M:%S").ok()
    );
    // the parser failure gives False (None here)
    assert_eq!(queue::parse_scheduled_datetime_impl(&v!("not a date")).unwrap(), None);
    assert_eq!(queue::parse_scheduled_datetime_impl(&Value::Bool(false)).unwrap(), None);
}

#[test]
fn test_estimate_email_size_matches_the_python_formula() {
    // len(json.dumps({}, ensure_ascii=False)) + len('') + 0 * 8 / 6 + 10 * 1024
    assert_eq!(
        outgoing::estimate_email_size_impl(&Value::Bool(false), &Value::Bool(false), &[]).unwrap(),
        2.0 + 0.0 + 0.0 + 10.0 * 1024.0
    );
    // headers {"a": 1} -> `{"a":1}` (7 bytes — the port serializes with
    // serde_json, without the Python `", "` separator), body "abc", one
    // 6-byte attachment
    let headers = vals! {"a": 1};
    assert_eq!(
        outgoing::estimate_email_size_impl(
            &Value::Object(headers),
            &v!("abc"),
            &[6.0],
        )
        .unwrap(),
        7.0 + 3.0 + 8.0 + 10.0 * 1024.0 // 8 / 6 factor because base 64 are 6 bits coded in 8 bits
    );
}

#[test]
fn test_transform_mention_links_for_email() {
    // no mention marker: unchanged
    let plain = v!("<p>hello</p>");
    assert_eq!(outgoing::transform_mention_links_for_email_impl(&plain), plain);
    // empty: unchanged
    assert_eq!(outgoing::transform_mention_links_for_email_impl(&v!("")), v!(""));
    // an o_mail_redirect anchor loses href/target and gains the mention style
    let body = v!(r#"<p><a href="/discuss" target="_blank" class="o_mail_redirect">@bob</a></p>"#);
    let transformed = outgoing::transform_mention_links_for_email_impl(&body);
    let text = transformed.as_str().unwrap();
    assert!(text.contains("o_mail_redirect"), "{text}");
    assert!(!text.contains("href"), "{text}");
    assert!(!text.contains("target"), "{text}");
    assert!(text.contains("color:#0d6efd; font-weight:bold;"), "{text}");
    // an o-discuss-mention anchor is transformed too
    let body = v!(r#"<p><a href="/discuss" class="o-discuss-mention">@bob</a></p>"#);
    let text = outgoing::transform_mention_links_for_email_impl(&body).as_str().unwrap().to_string();
    assert!(!text.contains("href"), "{text}");
    assert!(text.contains("color:#0d6efd; font-weight:bold;"), "{text}");
    // the other anchors stay
    let body = v!(r#"<p><a href="https://example.org">x</a></p>"#);
    assert_eq!(outgoing::transform_mention_links_for_email_impl(&body), body);
    // the marker without any matching anchor: unchanged (the Python early
    // return after the empty xpath result)
    let body = v!(r#"<p>o_mail_redirect in plain text</p>"#);
    assert_eq!(outgoing::transform_mention_links_for_email_impl(&body), body);
}

#[tokio::test]
async fn test_search_body_content_returns_the_body_html_leaf() {
    let recs = test_recs();
    // Python: `_search_body_content('ilike', 'x')` -> [('body_html', 'ilike', 'x')]
    let ret = call_method(&recs, "_search_body_content", &[v!("ilike"), v!("x")], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else {
        panic!("a domain value");
    };
    assert_eq!(value.py_repr(), "[('body_html', 'ilike', 'x')]");
}

#[test]
fn test_get_notification_status_maps_the_states() {
    // the mapping table of `_get_notification_status` (mail_mail.py:1086-1092)
    assert_eq!(queue::notification_status_of("outgoing"), "ready");
    assert_eq!(queue::notification_status_of("sent"), "sent");
    assert_eq!(queue::notification_status_of("received"), "sent");
    assert_eq!(queue::notification_status_of("exception"), "exception");
    assert_eq!(queue::notification_status_of("cancel"), "canceled");
    // an unknown state falls back on 'ready' (the Python `.get(state, 'ready')`)
    assert_eq!(queue::notification_status_of("whatever"), "ready");
}

#[test]
fn test_fields_in_class_fixture() {
    // the fixture class carries the same fields the ModelDef declares
    let recs = test_recs();
    let names: Vec<&String> = recs.class().fields.keys().collect();
    assert!(names.contains(&&"mail_message_id".to_string()));
    assert!(names.contains(&&"state".to_string()));
    // FieldDef sanity: `mail_message_id_int` is not stored by default
    // (computed fields are not stored unless store=True — fields.py)
    let fields = MailMail.fields();
    let int_field = fields.iter().find(|f| f.name == "mail_message_id_int").unwrap();
    assert_eq!(int_field.store, None);
    let _: &FieldDef = int_field;
}
