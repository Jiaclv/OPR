//! Tests of the `mail_thread.py:186-1576` port (unit mail-mdl-mail_thread_2).

use std::sync::{Arc, Mutex, OnceLock};

use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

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

// ---------------------------------------------------------------------------
// The tracking methods against `cr.precommit.data` (a null cursor carries the
// `Callbacks` of the port; no database is needed).
// ---------------------------------------------------------------------------

/// The `message_post` calls the `_track_log` tests observe.
static MESSAGE_POST_CALLS: OnceLock<Mutex<Vec<Object>>> = OnceLock::new();
/// The `_message_log_batch` calls of the batching branch.
static LOG_BATCH_CALLS: OnceLock<Mutex<Vec<Object>>> = OnceLock::new();
/// The `record_init_values` the `_track_log_get_default_subtype` override
/// receives.
static SUBTYPE_ARGS: OnceLock<Mutex<Vec<Value>>> = OnceLock::new();

fn calls_of(slot: &'static OnceLock<Mutex<Vec<Object>>>) -> std::sync::MutexGuard<'static, Vec<Object>> {
    slot.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap()
}

odoo_orm::method! {
    /// `message_post` stand-in: records its kwargs.
    async fn stub_message_post(recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        MESSAGE_POST_CALLS
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .unwrap()
            .push(kwargs.clone());
        Ok(Ret::Records(recs.env().model("mail.message")))
    }
}

odoo_orm::method! {
    /// `_message_log_batch` stand-in: records its kwargs.
    async fn stub_message_log_batch(_recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        LOG_BATCH_CALLS
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .unwrap()
            .push(kwargs.clone());
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_track_log_get_default_subtype` override: a non-empty subtype recordset,
    /// recording the `record_init_values` it receives.
    async fn stub_track_log_get_default_subtype(
        recs: &Records,
        args: &[Value],
        _kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        SUBTYPE_ARGS
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .unwrap()
            .push(args.first().cloned().unwrap_or(Value::Null));
        Ok(Ret::Records(recs.env().model("mail.message.subtype").browse(vec![Id::Db(1)])))
    }
}

odoo_orm::method! {
    /// The `_track_clear` of the class behind `mail.thread` (the port of the
    /// `mail.track.mixin` method the super call goes through).
    async fn stub_track_clear_base(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_fallback_lang` stand-in: the same recordset.
    async fn stub_fallback_lang(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Records(recs.clone()))
    }
}

odoo_orm::method! {
    /// `ir.config_parameter.get_int` stand-in: 0 (the callers fall back on
    /// their default).
    async fn stub_get_int(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(0)))
    }
}

/// Install `method` in front of the chain of its name.
fn install(class: &mut odoo_orm::model_class::ModelClass, method: Method) {
    let chain = class
        .methods
        .entry(method.name.to_string())
        .or_insert_with(|| Arc::new(MethodChain::from_methods(Vec::new())));
    let mut methods: Vec<Method> = chain.0.iter().map(|m| (**m).clone()).collect();
    methods.insert(0, method);
    *chain = Arc::new(MethodChain::from_methods(methods));
}

/// A `mail.thread` recordset carrying `ids`, with this unit's methods and the
/// stubs above, over a null cursor (the `precommit.data` of the test). The
/// fields of the defining unit (`mail_thread.rs`) are not part of this unit
/// crate; the tracking methods read none.
fn track_fixture(
    db: &str,
    with_subtype_override: bool,
    ids: &[i64],
) -> (Records, std::sync::MutexGuard<'static, ()>) {
    // the capture slots are process-global: serialize the track tests and reset
    // them
    static TRACK_TEST_LOCK: Mutex<()> = Mutex::new(());
    let lock = TRACK_TEST_LOCK.lock().unwrap();
    calls_of(&MESSAGE_POST_CALLS).clear();
    calls_of(&LOG_BATCH_CALLS).clear();
    SUBTYPE_ARGS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap().clear();

    let mut registry = Registry::init(db, Vec::new());
    let mut class = ModelClass::new("mail.thread", ModelMeta::new("mail.thread"));
    // the class behind `mail.thread` first, so the super call of `_track_clear`
    // reaches it (the port of the `mail.track.mixin` method)
    install(&mut class, Method::new("_track_clear", stub_track_clear_base));
    for method in MailThreadMethods.methods() {
        install(&mut class, method);
    }
    if with_subtype_override {
        install(
            &mut class,
            Method::new("_track_log_get_default_subtype", stub_track_log_get_default_subtype),
        );
    }
    install(&mut class, Method::new("message_post", stub_message_post));
    install(&mut class, Method::new("_message_log_batch", stub_message_log_batch));
    install(&mut class, Method::new("_fallback_lang", stub_fallback_lang));
    registry.set_model("mail.thread", Arc::new(class));

    let subtype_class = ModelClass::new("mail.message.subtype", ModelMeta::new("mail.message.subtype"));
    registry.set_model("mail.message.subtype", Arc::new(subtype_class));
    let message_class = ModelClass::new("mail.message", ModelMeta::new("mail.message"));
    registry.set_model("mail.message", Arc::new(message_class));

    let mut config_class =
        ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
    install(&mut config_class, Method::new("get_int", stub_get_int));
    registry.set_model("ir.config_parameter", Arc::new(config_class));

    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("mail.thread").unwrap();
    (Records::new(env, class, ids), lock)
}

#[tokio::test]
async fn test_track_clear_pops_the_precommit_data() {
    let (recs, _lock) = track_fixture("test_db_mail_thread_2_clear", false, &[5]);
    let cr = recs.env().cr();
    cr.precommit.data_set("mail.tracking.message.mail.thread", v!({"5": "Body"}));
    cr.precommit.data_set("mail.tracking.author.mail.thread", v!({"5": 3}));
    cr.precommit.data_set("other.key", v!(true));
    recs.call("_track_clear", &[], &Object::new()).await.unwrap();
    // the two keys of this model are popped, the others survive
    assert_eq!(cr.precommit.data_get("mail.tracking.message.mail.thread"), None);
    assert_eq!(cr.precommit.data_get("mail.tracking.author.mail.thread"), None);
    assert_eq!(cr.precommit.data_get("other.key"), Some(v!(true)));
}

#[tokio::test]
async fn test_track_set_log_message_and_author_write_the_precommit_data() {
    let (recs, _lock) = track_fixture("test_db_mail_thread_2_set", false, &[5, 7]);
    recs.call("_track_set_log_message", &[v!("Hello")], &Object::new()).await.unwrap();
    recs.call("_track_set_log_author", &[v!([3])], &Object::new()).await.unwrap();
    let cr = recs.env().cr();
    assert_eq!(
        cr.precommit.data_get("mail.tracking.message.mail.thread"),
        Some(v!({"5": "Hello", "7": "Hello"}))
    );
    // the author travels as its id
    assert_eq!(
        cr.precommit.data_get("mail.tracking.author.mail.thread"),
        Some(v!({"5": 3, "7": 3}))
    );
}

#[tokio::test]
async fn test_track_log_posts_the_logged_body_with_its_author() {
    let (recs, _lock) = track_fixture("test_db_mail_thread_2_log_post", true, &[5]);
    let cr = recs.env().cr();
    // the body of `_track_set_log_message` takes priority over the default one
    cr.precommit.data_set("mail.tracking.message.mail.thread", v!({"5": "Body!"}));
    cr.precommit.data_set("mail.tracking.author.mail.thread", v!({"5": 3}));
    let trackings = v!({"5": v!([v!(["stage_id"]), v!([v!({"field_name": "stage_id", "old_value": 1})])])});
    let track_init = v!({"5": v!({"stage_id": 1})});
    recs
        .call("_track_log", &[track_init, trackings], &vals! {"track_records": null})
        .await
        .unwrap();

    let calls = calls_of(&MESSAGE_POST_CALLS);
    assert_eq!(calls.len(), 1, "one message_post per tracked record");
    let kwargs = &calls[0];
    assert_eq!(kwargs.get("body"), Some(&v!("Body!")));
    assert_eq!(kwargs.get("author_id"), Some(&v!(3)));
    assert_eq!(kwargs.get("subtype_id"), Some(&v!(1)));
    assert_eq!(kwargs.get("message_type"), Some(&v!("tracking")));
    assert_eq!(
        kwargs.get("tracking_values"),
        Some(&v!([v!({"field_name": "stage_id", "old_value": 1})]))
    );
    // the override received the initial values projected on the changes
    let args = SUBTYPE_ARGS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap();
    assert_eq!(args.len(), 1);
    assert_eq!(args[0], v!({"stage_id": 1}));
}

#[tokio::test]
async fn test_track_log_batches_the_no_subtype_logs() {
    let (recs, _lock) = track_fixture("test_db_mail_thread_2_log_batch", false, &[5, 7]);
    let trackings = v!({
        "5": v!([v!(["stage_id"]), v!([v!({"field_name": "stage_id"})])]),
        "7": v!([v!(["stage_id"]), v!([v!({"field_name": "stage_id"})])]),
    });
    let track_init = v!({"5": v!({"stage_id": 1}), "7": v!({"stage_id": 2})});
    recs.call("_track_log", &[track_init, trackings], &Object::new()).await.unwrap();

    let calls = calls_of(&LOG_BATCH_CALLS);
    assert_eq!(calls.len(), 1, "one batched `_message_log_batch`");
    let kwargs = &calls[0];
    assert_eq!(
        kwargs.get("bodies"),
        Some(&v!({"5": "", "7": ""})),
        "the default body of `_track_log_get_default_body`"
    );
    assert_eq!(kwargs.get("author_id"), Some(&null));
    assert_eq!(kwargs.get("message_type"), Some(&v!("tracking")));
    assert_eq!(
        kwargs.get("tracking_values"),
        Some(&v!({
            "5": v!([v!({"field_name": "stage_id"})]),
            "7": v!([v!({"field_name": "stage_id"})]),
        }))
    );
    assert!(calls_of(&MESSAGE_POST_CALLS).is_empty(), "no subtype: no message_post");
}

#[tokio::test]
async fn test_track_log_reads_the_target_bodies() {
    let (recs, _lock) = track_fixture("test_db_mail_thread_2_log_target", true, &[5]);
    let cr = recs.env().cr();
    // `_track_set_log_message_for_target` stores per target record, per parent
    // model, per parent id
    let track_records = shared::model_ids_to_value("crm.lead", &[Id::Db(11)]);
    recs.call("_track_set_log_message_for_target", &[v!("Target body"), track_records.clone()], &Object::new())
        .await
        .unwrap();
    assert_eq!(
        cr.precommit.data_get("mail.tracking.target.message.crm.lead"),
        Some(v!({"11": v!({"mail.thread": v!({"5": "Target body"})})}))
    );

    let trackings = v!({"5": v!([v!(["stage_id"]), v!([v!({"field_name": "stage_id"})])])});
    let track_init = v!({"5": v!({"stage_id": 1})});
    recs
        .call("_track_log", &[track_init, trackings], &vals! {"track_records": track_records})
        .await
        .unwrap();
    let calls = calls_of(&MESSAGE_POST_CALLS);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].get("body"), Some(&v!("Target body")));
}

#[tokio::test]
async fn test_track_prepare_and_finalize_for_template() {
    let (recs, _lock) = track_fixture("test_db_mail_thread_2_template", false, &[7]);
    let cr = recs.env().cr();
    recs.call("_track_prepare_for_template", &[v!(["stage_id"])], &Object::new()).await.unwrap();
    assert_eq!(
        cr.precommit.data_get("mail.tracking.create.mail.thread"),
        Some(v!({"7": v!(["stage_id"])}))
    );

    // `_track_finalize_for_template` posts on the sudo'd records and clears the
    // key; `_track_post_template` runs with the empty parameters of this class
    let Ret::Value(finalized) =
        recs.call("_track_finalize_for_template", &[], &Object::new()).await.unwrap()
    else {
        panic!("_track_finalize_for_template returns its data");
    };
    assert_eq!(finalized, v!({"7": v!(["stage_id"])}));
    assert!(calls_of(&MESSAGE_POST_CALLS).is_empty(), "no `_track_template` here");
    assert_eq!(cr.precommit.data_get("mail.tracking.create.mail.thread"), None);
}

#[test]
fn test_message_headers_of_the_raw_bytes() {
    // the message crosses the `Value` boundary as raw RFC 2822 bytes
    let raw = "Return-Path: bounce@example.com\r\n\
               From: x@y\r\n\
               To: a@example.com\r\n\
               To: b@example.com\r\n\
               Subject: =?utf-8?b?SGVsbG8=?=\r\n\
               Content-Type: multipart/report; report-type=delivery-status; boundary=xyz\r\n\
               \r\n\
               body";
    let headers = shared::message_headers_of(&Value::binary(raw.as_bytes())).unwrap();
    assert_eq!(headers.return_path, "bounce@example.com");
    assert_eq!(headers.subject, "Hello", "message.get decodes the encoded word");
    assert_eq!(headers.to, "a@example.com", "message['To'] reads the first value");

    // `message.get_content_type()` is the lowercased maintype/subtype, with the
    // `text/plain` default when there is no Content-Type header
    assert_eq!(
        shared::message_content_type_of(&Value::binary(raw.as_bytes())).unwrap(),
        "multipart/report"
    );
    let plain = "From: x@y\r\nSubject: hi\r\n\r\nbody";
    assert_eq!(
        shared::message_content_type_of(&Value::binary(plain.as_bytes())).unwrap(),
        "text/plain"
    );
}
