//! Tests of the `mail_thread.py:186-1576` port (unit mail-mdl-mail_thread_2).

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
            "_compute_message_partner_ids",
            "_inverse_message_partner_ids",
            "_search_message_partner_ids",
            "_compute_message_is_follower",
            "_search_message_is_follower",
            "_compute_has_message",
            "_search_has_message",
            "_compute_message_needaction",
            "_search_message_needaction",
            "_compute_message_has_error",
            "_search_message_has_error",
            "_compute_message_attachment_count",
            "create",
            "write",
            "unlink",
            "get_empty_list_help",
            "get_views",
            "_compute_field_value",
            "_creation_subtype",
            "_creation_message",
            "_check_can_update_message_content",
            "_track_clear",
            "_track_execute",
            "_track_set_log_author",
            "_track_set_log_message",
            "_track_set_log_message_for_target",
            "_track_add",
            "_track_record",
            "_track_log",
            "_track_log_get_default_body",
            "_track_log_get_default_subtype",
            "_track_clear_for_template",
            "_track_prepare_for_template",
            "_track_finalize_for_template",
            "_track_post_template",
            "_track_template_parameters",
            "_routing_warn",
            "_routing_create_bounce_email",
            "_routing_handle_bounce",
            "_routing_check_route",
            "_routing_reset_bounce",
            "_detect_is_bounce",
            "_detect_loop_sender_domain",
            "_detect_loop_sender",
            "_detect_loop_headers",
            "_detect_write_to_catchall",
            "message_route",
            "_message_route_process",
            "message_process",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("_search_message_partner_ids").model);
    assert!(flags_of("_search_message_is_follower").model);
    assert!(flags_of("_search_message_needaction").model);
    assert!(flags_of("_search_message_has_error").model);
    assert!(flags_of("get_empty_list_help").model);
    assert!(flags_of("get_views").model);
    assert!(flags_of("_routing_handle_bounce").model);
    assert!(flags_of("_routing_check_route").model);
    assert!(flags_of("_routing_reset_bounce").model);
    assert!(flags_of("_detect_is_bounce").model);
    assert!(flags_of("_detect_loop_sender_domain").model);
    assert!(flags_of("_detect_loop_sender").model);
    assert!(flags_of("_detect_loop_headers").model);
    assert!(flags_of("_detect_write_to_catchall").model);
    assert!(flags_of("message_route").model);
    assert!(flags_of("_message_route_process").model);
    assert!(flags_of("message_process").model);
    // @api.model_create_multi
    assert!(flags_of("create").create_multi);
    // @api.depends('message_follower_ids')
    assert_eq!(flags_of("_compute_message_partner_ids").depends, vec!["message_follower_ids"]);
    assert_eq!(flags_of("_compute_message_is_follower").depends, vec!["message_follower_ids"]);
    // no decorator on the plain compute methods
    assert!(!flags_of("_compute_has_message").model);
    assert!(!flags_of("write").model);
}

// ---------------------------------------------------------------------------
// Pure-logic tests: the Route shape and the header-based loop detection.
// ---------------------------------------------------------------------------

#[test]
fn test_route_value_round_trip() {
    use shared::Route;
    let route = Route {
        model: "crm.lead".to_string(),
        thread_id: Some(7),
        custom_values: Some(vals! {"team_id": v!(2)}),
        user_id: Some(4),
        alias_id: Some(11),
    };
    let parsed = Route::of_value(&route.to_value()).unwrap();
    assert_eq!(parsed.model, "crm.lead");
    assert_eq!(parsed.thread_id, Some(7));
    assert_eq!(
        parsed.custom_values.as_ref().and_then(|values| values.get("team_id")),
        Some(&v!(2))
    );
    assert_eq!(parsed.user_id, Some(4));
    assert_eq!(parsed.alias_id, Some(11));
    // falsy thread ids and aliases: 0 / False become None
    let value = v!(["crm.lead", 0, null, false, 0]);
    let parsed = Route::of_value(&value).unwrap();
    assert_eq!(parsed.thread_id, None);
    assert_eq!(parsed.user_id, None);
    assert_eq!(parsed.alias_id, None);
    assert!(parsed.custom_values.is_none());
    // a route is a 5-tuple
    assert!(Route::of_value(&v!(["crm.lead", 0, null, false])).is_err());
}

#[test]
fn test_detect_loop_headers() {
    // `_detect_loop_headers` (mail_thread.py:1143): a reply to a bounce
    // notification is ignored. The tag of the bounce message ids is
    // `-loop-detection-bounce-email@` (the message id is
    // `generate_tracking_message_id('loop-detection-bounce-email')`).
    let msg_dict = vals! {
        "references": "<ref-1@example.com> <1742.1-loop-detection-bounce-email@domain>",
        "in_reply_to": "",
    };
    assert!(routing::detect_loop_headers_impl(&msg_dict).unwrap());
    let msg_dict = vals! {
        "references": "<ref-1@example.com>",
        "in_reply_to": "<ref-2@example.com>",
    };
    assert!(!routing::detect_loop_headers_impl(&msg_dict).unwrap());
    // the In-Reply-To is checked too
    let msg_dict = vals! {
        "references": "",
        "in_reply_to": "<1742.1-loop-detection-bounce-email@domain>",
    };
    assert!(routing::detect_loop_headers_impl(&msg_dict).unwrap());
}

#[tokio::test]
async fn test_routing_warn_raises_only_when_asked() {
    // `_routing_warn` (mail_thread.py:797): the ValueError becomes an internal
    // error, and the sender only sees the short message
    let route = shared::Route {
        model: "crm.lead".to_string(),
        thread_id: None,
        custom_values: None,
        user_id: None,
        alias_id: None,
    };
    let short = "Mailbox unavailable - target model unspecified";
    let error = routing::routing_warn_impl("target model unspecified", "<msg-1>", &route, true)
        .await
        .expect_err("raise_exception raises the ValueError");
    assert!(format!("{error}").contains(short), "{error}");
    // raise_exception=False only logs
    routing::routing_warn_impl("target model unspecified", "<msg-1>", &route, false)
        .await
        .expect("no exception");
}
