//! Tests of the `discuss_channel.py:85-1579` port (unit
//! mail-mdl-discuss_discuss_channel_2).

use std::sync::Arc;

use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::*;

#[test]
fn test_defs_registers_the_extension() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    let meta = defs[0].meta();
    // `_inherit = 'discuss.channel'`, no `_name`: a pure extension
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["discuss.channel".to_string()]);
    // the fields belong to the defining unit
    assert!(defs[0].fields().is_empty());
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = DiscussChannelMethods.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_generate_random_token",
            "_constraint_from_message_id",
            "_constraint_parent_channel_id",
            "_constraint_partners_chat",
            "_constraint_group_id_channel",
            "_compute_display_name",
            "_compute_channel_name_member_ids",
            "_compute_can_join",
            "_compute_can_leave",
            "_compute_is_editable",
            "_compute_avatar_128",
            "_compute_avatar_cache_key",
            "_get_avatar_128_access_token",
            "_generate_avatar",
            "_compute_channel_partner_ids",
            "_inverse_channel_partner_ids",
            "_search_channel_partner_ids",
            "_member_indices",
            "_compute_member_indices",
            "_compute_is_member",
            "_search_is_member",
            "_compute_self_member_id",
            "_search_self_member_id",
            "_compute_can_self_edit_readonly_channel",
            "_compute_invited_member_ids",
            "_compute_meeting_dt",
            "_compute_member_count",
            "_compute_message_count",
            "_compute_group_public_id",
            "_compute_invitation_url",
            "_get_allowed_channel_member_create_params",
            "create",
            "action_reset_invitation_uuid",
            "_setup_builtin_channels",
            "_unlink_channel",
            "write",
            "_sync_field_names",
            "_update_last_interest_dt",
            "_sync_last_interest_dt",
            "_cron_sync_last_interest_dt",
            "_subscribe_users_automatically",
            "_subscribe_users_automatically_get_members",
            "action_unfollow",
            "_add_members",
            "_get_member_join_notification",
            "_get_invite_urls_by_emails",
            "get_invite_partner_domain",
            "invite_by_email",
            "_get_today_bounds",
            "_get_meeting_today_domain",
            "_get_meeting_ongoing_domain",
            "_get_call_notification_tag",
            "_has_recording_feature",
            "_has_transcription_feature",
            "_get_recording_address",
            "_rtc_cancel_invitations",
            "_notify_get_recipients",
            "_notify_get_recipients_groups",
            "_get_notify_valid_parameters",
            "_notify_thread",
            "_bus_send_attachment_ownership",
            "_notify_by_web_push_prepare_payload",
            "_notify_thread_by_web_push",
            "_message_receive_bounce",
            "_get_allowed_message_params",
            "_get_allowed_message_partner_ids",
            "message_post",
            "_message_post_after_hook",
            "_message_update_content",
            "_check_can_update_message_content",
            "_mail_get_operation_for_mail_message_operation",
            "_create_attachments_for_post",
            "_message_subscribe",
            "_should_invite_members_to_join_call",
            "_get_access_action",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("_generate_random_token").model);
    assert!(flags_of("_get_allowed_channel_member_create_params").model);
    assert!(flags_of("_setup_builtin_channels").model);
    // @api.model_create_multi
    assert!(flags_of("create").create_multi);
    // @api.ondelete(at_uninstall=False)
    assert!(flags_of("_unlink_channel").ondelete.is_some());
    // @api.readonly
    assert!(flags_of("get_invite_partner_domain").readonly);
    // the constrains decorators
    assert_eq!(flags_of("_constraint_from_message_id").constrains, vec!["from_message_id"]);
    assert_eq!(flags_of("_constraint_parent_channel_id").constrains, vec!["parent_channel_id"]);
    assert_eq!(flags_of("_constraint_partners_chat").constrains, vec!["channel_member_ids"]);
    assert_eq!(
        flags_of("_constraint_group_id_channel").constrains,
        vec!["group_public_id", "group_ids"]
    );
    // the depends decorators
    assert_eq!(
        flags_of("_compute_display_name").depends,
        vec!["channel_name_member_ids", "name"]
    );
    assert_eq!(flags_of("_compute_channel_name_member_ids").depends, vec!["channel_member_ids"]);
    assert_eq!(flags_of("_compute_can_join").depends, vec!["channel_type", "is_member"]);
    assert_eq!(flags_of("_compute_can_join").depends_context, vec!["uid", "guest"]);
    assert_eq!(
        flags_of("_compute_is_editable").depends,
        vec!["channel_type", "is_member", "group_public_id"]
    );
    assert_eq!(
        flags_of("_compute_avatar_128").depends,
        vec![
            "channel_type",
            "default_display_mode",
            "display_name",
            "image_128",
            "uuid",
            "channel_member_ids.partner_id.image_128",
            "channel_member_ids.partner_id.name",
        ]
    );
    assert_eq!(flags_of("_compute_avatar_cache_key").depends, vec!["avatar_128"]);
    assert_eq!(
        flags_of("_compute_channel_partner_ids").depends,
        vec!["channel_member_ids.partner_id"]
    );
    // no decorator at all on the plain helpers
    assert!(!flags_of("_generate_avatar").model);
    assert!(!flags_of("_member_indices").model);
    assert!(!flags_of("_search_channel_partner_ids").model);
    assert!(!flags_of("write").model);
    assert!(!flags_of("_search_is_member").model);
}

// ---------------------------------------------------------------------------
// Domain-building methods (no database needed)
// ---------------------------------------------------------------------------

/// A `discuss.channel` recordset over a null cursor, with this unit's methods
/// installed. `res.users` is registered too and its `tz` seeded in the cache —
/// the fallback of `_get_today_bounds` reads `env.user().tz` (the null cursor
/// has no row for the user).
async fn channel_fixture(db: &str) -> Records {
    let mut registry = Registry::init(db, Vec::new());
    let mut class = ModelClass::new("discuss.channel", ModelMeta::new("discuss.channel"));
    for method in DiscussChannelMethods.methods() {
        install_method(&mut class, method);
    }
    registry.set_model("discuss.channel", Arc::new(class));
    let mut users_class = ModelClass::new("res.users", ModelMeta::new("res.users"));
    users_class
        .fields
        .insert("tz".to_string(), odoo_orm::fields::FieldDef::char("tz"));
    registry.set_model("res.users", Arc::new(users_class));
    let env = Environment::null_cursor(Arc::new(registry));
    env.user().update_cache(vals! {"tz": null}, false).await.unwrap();
    env.model("discuss.channel")
}

/// Install `method` at the front of the chain of its name.
fn install_method(class: &mut odoo_orm::model_class::ModelClass, method: Method) {
    let chain = class
        .methods
        .entry(method.name.to_string())
        .or_insert_with(|| Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new())));
    let mut methods: Vec<Method> = chain.0.iter().map(|m| (**m).clone()).collect();
    methods.insert(0, method);
    *chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods));
}

#[tokio::test]
async fn test_get_meeting_today_domain_leafs() {
    let recs = channel_fixture("test_db_channel_meeting_today").await;
    let ret = recs.call("_get_meeting_today_domain", &[], &Object::new()).await.unwrap();
    let Ret::Value(domain) = ret else { panic!("a domain value") };
    let items = domain.as_slice().unwrap_or_default();
    assert_eq!(items.len(), 5);
    assert_eq!(&items[..3], &[v!("&"), v!("&"), v!(["default_display_mode", "=", "video_full_screen"])]);
    // `Domain("create_date", ">=", start_of_day) & Domain("create_date", "<=",
    //  end_of_day)` — the bounds are the UTC datetimes of the current day
    fn bound_of(leaf: &Value) -> &[Value] {
        leaf.as_slice().unwrap()
    }
    assert_eq!(bound_of(&items[3])[0].as_str(), Some("create_date"));
    assert_eq!(bound_of(&items[3])[1].as_str(), Some(">="));
    let start = bound_of(&items[3])[2].as_datetime().expect("a datetime bound");
    assert_eq!(bound_of(&items[4])[0].as_str(), Some("create_date"));
    assert_eq!(bound_of(&items[4])[1].as_str(), Some("<="));
    let end = bound_of(&items[4])[2].as_datetime().expect("a datetime bound");
    assert!(start < end);
}

#[tokio::test]
async fn test_get_meeting_ongoing_domain_leafs() {
    let recs = channel_fixture("test_db_channel_meeting_ongoing").await;
    let ret = recs.call("_get_meeting_ongoing_domain", &[], &Object::new()).await.unwrap();
    let Ret::Value(domain) = ret else { panic!("a domain value") };
    assert_eq!(
        domain,
        v!([
            v!("&"),
            v!(["default_display_mode", "=", "video_full_screen"]),
            v!(["call_history_ids", "any", v!([v!(["end_dt", "=", false])])]),
        ])
    );
}

#[tokio::test]
async fn test_mail_get_operation_for_write_and_create() {
    use shared::ret_value;
    let recs = channel_fixture("test_db_channel_mail_operation").await;
    // `write`: no specific ORM rights, controllers are used instead
    let ret = recs
        .call("_mail_get_operation_for_mail_message_operation", &[v!("write")], &Object::new())
        .await
        .unwrap();
    assert_eq!(ret_value(ret, "operation").unwrap(), v!([]));
    // `create`: the read-only channel guard
    let ret = recs
        .call("_mail_get_operation_for_mail_message_operation", &[v!("create")], &Object::new())
        .await
        .unwrap();
    let Ret::Value(operations) = ret else { panic!("a list of pairs") };
    assert_eq!(
        operations,
        v!([v!([
            v!(["|", v!(["is_readonly", "=", false]), v!(["can_self_edit_readonly_channel", "=", true])]),
            v!("read"),
        ])])
    );
}

#[tokio::test]
async fn test_message_subscribe_is_refused() {
    let recs = channel_fixture("test_db_channel_subscribe").await;
    let err = recs.call("_message_subscribe", &[], &Object::new()).await.unwrap_err();
    assert!(
        err.to_string().contains("Adding followers on channels is not possible"),
        "{err}"
    );
}

#[test]
fn test_value_boundary_helpers() {
    use shared::*;
    // ids / first id of a recordset value
    assert_eq!(ids_of_value(&v!(3)), vec![Id::Db(3)]);
    assert_eq!(ids_of_value(&v!([3, 5])), vec![Id::Db(3), Id::Db(5)]);
    assert_eq!(first_id_of_value(&v!([7, 9])), v!(7));
    assert_eq!(first_id_of_value(&Value::Bool(false)), Value::Bool(false));
    // the leaf helper
    assert_eq!(leaf("a", "=", v!(1)), v!(["a", "=", 1]));
    // the sentinels are stable strings
    assert_eq!(POST_LEAVE_MESSAGE, "__post_leave_message__");
    assert_eq!(BYPASS_CREATE_CHECK, "__bypass_create_check__");
    // the operational SQL errors (the psycopg2.OperationalError stand-in)
    assert!(!is_operational_error(&OdooError::Sql(odoo::exceptions::SqlError::client_side("boom"))));
}
