//! Tests of the `mail_thread.py:3043-4519` port (unit mail-mdl-mail_thread_4).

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
    let methods = MailThreadNotifyMethods.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            // mail_thread.py:3043-3273
            "_message_log_batch",
            "set_message_pin",
            "_message_compute_author",
            "_message_compute_body_with_trackings",
            "_message_compute_real_author",
            "_message_compute_parent_id",
            "_message_compute_subject",
            "_message_create",
            // mail_thread.py:3275-3450
            "_get_message_create_valid_field_names",
            "_get_message_create_ignore_field_names",
            "_get_message_parameters_updated_for_rendering",
            "_get_source_from_ref",
            "_get_log_valid_parameters",
            "_get_notify_valid_parameters",
            "_is_notification_scheduled",
            "_raise_for_invalid_parameters",
            // mail_thread.py:3452-3890
            "_notify_cancel_by_type_generic",
            "notify_cancel_by_type",
            "_notify_thread",
            "_notify_thread_by_inbox",
            "_notify_thread_by_email",
            "_notify_get_classified_recipients_iterator",
            // mail_thread.py:3892-4151
            "_notify_by_email_prepare_rendering_context",
            "_notify_by_email_render_layout",
            "_notify_by_email_get_base_mail_values",
            "_notify_by_email_get_final_mail_values",
            "_notify_by_email_get_base_notification_values",
            // mail_thread.py:4153-4308
            "_notify_thread_by_web_push",
            "_web_push_get_partners_parameters",
            "_web_push_send_notification",
            "_notify_by_web_push_prepare_payload",
            // mail_thread.py:4310-4519
            "_notify_get_recipients",
            "_notify_get_recipients_groups",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("_is_notification_scheduled").model);
    assert!(flags_of("notify_cancel_by_type").model);
    // no decorator on the other methods
    assert!(!flags_of("_message_log_batch").model);
    assert!(!flags_of("_notify_thread").model);
    assert!(!flags_of("_notify_get_recipients").model);
    assert!(!flags_of("_message_create").model);
}

#[test]
fn test_local_copies_of_the_shared_constants() {
    // the class / module attributes the mail_thread unit keeps as constants —
    // the local copies (unit crates cannot name each other)
    assert_eq!(messages::MAIL_FLAT_THREAD, true);
    assert_eq!(notify_email::CUSTOMER_HEADERS_LIMIT_COUNT, 50);
}
