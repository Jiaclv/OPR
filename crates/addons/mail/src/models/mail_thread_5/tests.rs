//! Tests of the `mail_thread.py:4521-5487` port (unit mail-mdl-mail_thread_5).

use std::sync::{Arc, Mutex, OnceLock};

use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::*;
use super::shared::ret_value;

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
            "_notify_get_recipients_groups_fillup",
            "_notify_get_recipients_classify",
            "_notify_get_recipients_for_extra_notifications",
            "_notify_get_action_link",
            "_notify_thread_with_out_of_office",
            "_notify_thread_with_out_of_office_get_additional_users",
            "_encode_link",
            "_get_action_link_params",
            "_get_model_description",
            "_web_push_truncate_payload",
            "_truncate_payload_get_max_payload_length",
            "message_update_siblings_subscription",
            "message_subscribe",
            "_message_subscribe",
            "message_unsubscribe",
            "_message_auto_subscribe_followers",
            "_message_auto_subscribe_notify",
            "_message_auto_subscribe",
            "message_get_followers",
            "_store_message_followers_fields",
            "message_change_thread",
            "_message_update_content",
            "_clean_empty_message",
            "_store_message_update_extra_fields",
            "_store_thread_fields",
            "_get_mail_thread_data_attachments",
            "_store_target",
            "_get_allowed_message_params",
            "_get_allowed_access_params",
            "_get_thread_with_access",
            "_get_customer_portal_message_types",
            "_get_share_message_domain",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("_encode_link").model);
    assert!(flags_of("_get_model_description").model);
    assert!(flags_of("_web_push_truncate_payload").model);
    assert!(flags_of("_get_allowed_access_params").model);
    // @api.readonly
    assert!(flags_of("message_get_followers").readonly);
    // no decorator on the plain methods
    assert!(!flags_of("_notify_get_action_link").model);
    assert!(!flags_of("message_subscribe").model);
    assert!(!flags_of("_get_thread_with_access").model);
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

// ---------------------------------------------------------------------------
// Pure helpers: the sorted url_encode of werkzeug and the STORE target pair.
// ---------------------------------------------------------------------------

#[test]
fn test_url_encode_sorted_matches_werkzeug() {
    // `urls.url_encode(params, sort=True)`: keys sorted, `quote_plus` values
    use shared::url_encode_sorted;
    let mut params = Object::new();
    params.insert("model".to_string(), v!("sale.order"));
    params.insert("res_id".to_string(), v!(42));
    params.insert("token".to_string(), v!("a b&c=d"));
    assert_eq!(url_encode_sorted(&params), "model=sale.order&res_id=42&token=a+b%26c%3Dd");
    let mut params = Object::new();
    params.insert("z".to_string(), v!("x.y-z*d~e"));
    params.insert("a".to_string(), v!("<&>"));
    // the keys are sorted first
    assert_eq!(url_encode_sorted(&params), "a=%3C%26%3E&z=x.y-z*d~e");
}

#[tokio::test]
async fn test_store_target_pairs_the_thread_with_its_key() {
    let recs = fixture("test_db_mail_thread_5_store_target", &[]);
    let ret = recs.call("_store_target", &[], &Object::new()).await.unwrap();
    assert_eq!(ret_value(ret, "_store_target").unwrap(), v!([false, "thread"]));

    let recs = fixture("test_db_mail_thread_5_store_target_one", &[5]);
    let ret = recs.call("_store_target", &[], &Object::new()).await.unwrap();
    assert_eq!(ret_value(ret, "_store_target").unwrap(), v!([5, "thread"]));
}

// ---------------------------------------------------------------------------
// The controllers security helpers.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_security_helpers_shapes() {
    let recs = fixture("test_db_mail_thread_5_security", &[5]);
    let ret_value_of = |ret| ret_value(ret, "helper").unwrap();

    assert_eq!(
        ret_value_of(recs.call("_get_allowed_message_params", &[], &Object::new()).await.unwrap()),
        v!(["email_add_signature", "message_type", "subject", "subtype_xmlid"]),
    );
    assert_eq!(
        ret_value_of(recs.call("_get_allowed_access_params", &[], &Object::new()).await.unwrap()),
        v!([]),
    );
    assert_eq!(
        ret_value_of(recs.call("_get_customer_portal_message_types", &[], &Object::new()).await.unwrap()),
        v!(["auto_comment", "comment", "email", "email_outgoing"]),
    );
    // `_get_share_message_domain` returns the SHARE_DOMAIN legacy value
    assert_eq!(
        ret_value_of(recs.call("_get_share_message_domain", &[], &Object::new()).await.unwrap()),
        v!([
            "&",
            "&",
            v!(["message_type", "!=", "tracking"]),
            v!(["is_internal", "=", false]),
            v!(["subtype_id.internal", "=", false]),
        ]),
    );
}

#[tokio::test]
async fn test_get_thread_with_access_without_access_returns_the_thread_or_empty() {
    // a thread id that does not exist (the null cursor selects nothing): the
    // empty recordset, like Python's `self.browse()`
    let recs = fixture("test_db_mail_thread_5_thread_access", &[5]);
    let ret = recs
        .call("_get_thread_with_access", &[v!(7)], &vals! {"mode": "read"})
        .await
        .unwrap();
    assert!(matches!(ret, Ret::Records(thread) if thread.is_empty()));

    // an unexpected access parameter is warned about and ignored
    let ret = recs
        .call("_get_thread_with_access", &[v!(7)], &vals! {"mode": "read", "bogus_param": true})
        .await
        .unwrap();
    assert!(matches!(ret, Ret::Records(thread) if thread.is_empty()));
}

// ---------------------------------------------------------------------------
// The followers API guards and the _insert_followers hand-off.
// ---------------------------------------------------------------------------

/// The `_insert_followers` calls the `mail.followers` stub records (with the
/// registry db name of the fixture, so the parallel tests do not mix).
static INSERT_CALLS: OnceLock<Mutex<Vec<(String, Vec<Value>, Object)>>> = OnceLock::new();

/// The `_insert_followers` calls of one fixture db (cloned out of the lock so
/// an assertion failure cannot poison it).
fn insert_calls(db: &str) -> Vec<(Vec<Value>, Object)> {
    INSERT_CALLS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap()
        .iter()
        .filter(|(name, _, _)| name == db)
        .map(|(_, args, kwargs)| (args.clone(), kwargs.clone()))
        .collect()
}

odoo_orm::method! {
    /// `mail.followers._insert_followers` stand-in: records its call.
    async fn stub_insert_followers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        INSERT_CALLS
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .unwrap()
            .push((recs.env().registry().db_name.clone(), args.to_vec(), kwargs.clone()));
        Ok(Ret::Value(v!([])))
    }
}

odoo_orm::method! {
    /// `res.users._is_public` stand-in: False.
    async fn stub_is_public(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(false)))
    }
}

odoo_orm::method! {
    /// `res.users._is_internal` stand-in: True.
    async fn stub_is_internal(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(true)))
    }
}

/// The `mail.thread` fixture with this unit's methods, the `mail.followers`
/// hand-off stub and the `res.users` / `res.partner` classes the access
/// checks read, over a null cursor (no database).
fn fixture(db: &str, ids: &[i64]) -> Records {
    let mut registry = Registry::init(db, Vec::new());

    let mut class = ModelClass::new("mail.thread", ModelMeta::new("mail.thread"));
    class.fields.insert("id".to_string(), FieldDef::id());
    for method in MailThreadMethods.methods() {
        install(&mut class, method);
    }
    registry.set_model("mail.thread", Arc::new(class));

    // the message model, with the fields the notify bodies read
    let mut message_class = ModelClass::new("mail.message", ModelMeta::new("mail.message"));
    message_class.fields.insert("id".to_string(), FieldDef::id());
    message_class.fields.insert("model".to_string(), FieldDef::char("model"));
    message_class.fields.insert("res_id".to_string(), FieldDef::integer("res_id"));
    registry.set_model("mail.message", Arc::new(message_class));

    // the follower model of the hand-off
    let mut followers_class = ModelClass::new("mail.followers", ModelMeta::new("mail.followers"));
    followers_class.fields.insert("id".to_string(), FieldDef::id());
    install(&mut followers_class, Method::new("_insert_followers", stub_insert_followers));
    registry.set_model("mail.followers", Arc::new(followers_class));

    // the user and partner models of the access checks
    let mut users_class = ModelClass::new("res.users", ModelMeta::new("res.users"));
    users_class.fields.insert("id".to_string(), FieldDef::id());
    install(&mut users_class, Method::new("_is_public", stub_is_public));
    install(&mut users_class, Method::new("_is_internal", stub_is_internal));
    users_class
        .fields
        .insert("partner_id".to_string(), FieldDef::many2one("partner_id", "res.partner"));
    registry.set_model("res.users", Arc::new(users_class));
    let mut partners_class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partners_class.fields.insert("id".to_string(), FieldDef::id());
    // the filter of message_subscribe reads it
    partners_class.fields.insert("active".to_string(), FieldDef::boolean("active").store(true));
    registry.set_model("res.partner", Arc::new(partners_class));

    // the model defaults of the base addon: reading `partner_id` of the user
    // (a record the null cursor does not know) computes its defaults
    let mut ir_default_class = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    install(&mut ir_default_class, Method::new("_get_model_defaults", stub_get_model_defaults));
    registry.set_model("ir.default", Arc::new(ir_default_class));

    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("mail.thread").unwrap();
    Records::new(env, class, ids)
}

#[tokio::test]
async fn test_message_subscribe_without_partners_is_true() {
    // Python: `if not self or not partner_ids: return True`
    let recs = fixture("test_db_mail_thread_5_subscribe_empty", &[]);
    let ret = ret_value(
        recs.call("message_subscribe", &[v!([3])], &Object::new()).await.unwrap(),
        "message_subscribe",
    )
    .unwrap();
    assert_eq!(ret, v!(true), "an empty recordset returns True");

    let recs = fixture("test_db_mail_thread_5_subscribe_no_partners", &[5]);
    let ret = ret_value(
        recs.call("message_subscribe", &[Value::Null], &Object::new()).await.unwrap(),
        "message_subscribe",
    )
    .unwrap();
    assert_eq!(ret, v!(true), "no partner ids returns True");
    assert!(insert_calls("test_db_mail_thread_5_subscribe_no_partners").is_empty(), "nothing was inserted");
}

#[tokio::test]
async fn test_message_subscribe_with_subtypes_uses_the_replace_policy() {
    let recs = fixture("test_db_mail_thread_5_subscribe", &[5]);
    recs.call("message_subscribe", &[v!([3, 4])], &vals! {"subtype_ids": v!([1])}).await.unwrap();
    let calls = insert_calls("test_db_mail_thread_5_subscribe");
    assert_eq!(calls.len(), 1, "one _insert_followers call");
    let (args, kwargs) = &calls[0];
    assert_eq!(args[0], v!("mail.thread"));
    assert_eq!(args[1], v!([5]));
    // the inactive/private addresses are filtered out by the search (the null
    // cursor selects nothing), so the partner list arrives empty
    assert_eq!(args[2], v!([]));
    // subtypes were asked for: the replace policy (the per-partner dict is
    // empty because no partner survived the filter)
    assert_eq!(kwargs.get("subtypes"), Some(&Value::Object(Object::new())));
    assert_eq!(kwargs.get("existing_policy"), Some(&v!("replace")));
    assert_eq!(kwargs.get("check_existing"), Some(&v!(true)));
    assert_eq!(kwargs.get("customer_ids"), Some(&Value::Null));
}

#[tokio::test]
async fn test_message_subscribe_without_subtypes_uses_the_skip_policy() {
    let recs = fixture("test_db_mail_thread_5_subscribe_skip", &[5]);
    recs.call("message_subscribe", &[v!([3])], &Object::new()).await.unwrap();
    let calls = insert_calls("test_db_mail_thread_5_subscribe_skip");
    assert_eq!(calls.len(), 1);
    let (_args, kwargs) = &calls[0];
    assert_eq!(kwargs.get("subtypes"), Some(&Value::Null));
    assert_eq!(kwargs.get("existing_policy"), Some(&v!("skip")));
    assert_eq!(kwargs.get("customer_ids"), Some(&Value::Null), "not adding_current: no customer ids");
}

#[tokio::test]
async fn test_message_subscribe_of_the_current_user_carries_customer_ids() {
    // `adding_current`: the only partner is the user's partner (the null
    // cursor reads False), so `customer_ids` is an empty list
    let recs = fixture("test_db_mail_thread_5_subscribe_current", &[5]);
    let ret = ret_value(
        recs.call("message_subscribe", &[v!([false])], &Object::new()).await.unwrap(),
        "message_subscribe",
    )
    .unwrap();
    assert_eq!(ret, v!(true));
    let calls = insert_calls("test_db_mail_thread_5_subscribe_current");
    assert_eq!(calls.len(), 1);
    let (_args, kwargs) = &calls[0];
    assert_eq!(kwargs.get("customer_ids"), Some(&v!([])));
}

#[tokio::test]
async fn test_message_unsubscribe_without_partners_is_true() {
    let recs = fixture("test_db_mail_thread_5_unsubscribe", &[5]);
    let ret = ret_value(
        recs.call("message_unsubscribe", &[Value::Null], &Object::new()).await.unwrap(),
        "message_unsubscribe",
    )
    .unwrap();
    assert_eq!(ret, v!(true));
    assert!(insert_calls("test_db_mail_thread_5_unsubscribe").is_empty());
}

// ---------------------------------------------------------------------------
// The recipients groups: the fillup defaults and the classification.
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `mail.message._is_thread_message` stand-in: True.
    async fn stub_is_thread_message(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `ir.config_parameter.get_str` stand-in: the test base url.
    async fn stub_get_str(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!("http://localhost")))
    }
}

odoo_orm::method! {
    /// `ir.model.data._xmlid_to_res_id` stand-in: False.
    async fn stub_xmlid_to_res_id(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(false)))
    }
}

odoo_orm::method! {
    /// `_notify_get_recipients_groups` stand-in: the four default groups, as
    /// the ported mail_thread.py:4442 method returns them (the lambdas travel
    /// as their group name).
    async fn stub_recipients_groups(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(default_groups()))
    }
}

odoo_orm::method! {
    /// `check_access` stand-in: the superuser fixture allows everything.
    async fn stub_check_access(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `check_field_access` stand-in: the superuser fixture allows everything.
    async fn stub_check_field_access(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `ir.default._get_model_defaults` stand-in: no model defaults.
    async fn stub_get_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!([])))
    }
}

/// The `mail.thread` fixture for the notify tests: the message model with the
/// fields the fillup reads, the `_is_thread_message` / config-parameter /
/// xmlid stand-ins.
fn notify_fixture(db: &str, ids: &[i64]) -> Records {
    let mut registry = Registry::init(db, Vec::new());

    let mut class = ModelClass::new("mail.thread", ModelMeta::new("mail.thread"));
    for method in MailThreadMethods.methods() {
        install(&mut class, method);
    }
    // `_notify_get_recipients_groups` belongs to the mail_thread_4 unit; the
    // stub of this fixture stands in for it
    install(&mut class, Method::new("_notify_get_recipients_groups", stub_recipients_groups));
    registry.set_model("mail.thread", Arc::new(class));

    let mut message_class = ModelClass::new("mail.message", ModelMeta::new("mail.message"));
    message_class.fields.insert("id".to_string(), FieldDef::id());
    message_class.fields.insert("model".to_string(), FieldDef::char("model"));
    message_class.fields.insert("res_id".to_string(), FieldDef::integer("res_id"));
    message_class.fields.insert("message_type".to_string(), FieldDef::char("message_type"));
    message_class
        .fields
        .insert("subtype_id".to_string(), FieldDef::many2one("subtype_id", "mail.message.subtype"));
    message_class
        .fields
        .insert("author_id".to_string(), FieldDef::many2one("author_id", "res.partner"));
    // the log-access columns the write path stamps
    message_class
        .fields
        .insert("create_uid".to_string(), FieldDef::many2one("create_uid", "res.users"));
    message_class
        .fields
        .insert("write_uid".to_string(), FieldDef::many2one("write_uid", "res.users"));
    message_class.fields.insert("create_date".to_string(), FieldDef::datetime("create_date"));
    message_class.fields.insert("write_date".to_string(), FieldDef::datetime("write_date"));
    install(&mut message_class, Method::new("_is_thread_message", stub_is_thread_message));
    // the `set` of the fixture tests goes through the write access checks
    install(&mut message_class, Method::new("check_access", stub_check_access));
    install(&mut message_class, Method::new("check_field_access", stub_check_field_access));
    registry.set_model("mail.message", Arc::new(message_class));

    // the comodel of the subtype_id many2one, and the partner/user comodels
    // of the message many2ones
    let mut subtype_class = ModelClass::new("mail.message.subtype", ModelMeta::new("mail.message.subtype"));
    subtype_class.fields.insert("id".to_string(), FieldDef::id());
    registry.set_model("mail.message.subtype", Arc::new(subtype_class));
    let mut users_class = ModelClass::new("res.users", ModelMeta::new("res.users"));
    users_class.fields.insert("id".to_string(), FieldDef::id());
    registry.set_model("res.users", Arc::new(users_class));
    let mut partners_class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partners_class.fields.insert("id".to_string(), FieldDef::id());
    registry.set_model("res.partner", Arc::new(partners_class));

    let mut config_class = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
    install(&mut config_class, Method::new("get_str", stub_get_str));
    registry.set_model("ir.config_parameter", Arc::new(config_class));

    let mut model_data_class = ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"));
    install(&mut model_data_class, Method::new("_xmlid_to_res_id", stub_xmlid_to_res_id));
    registry.set_model("ir.model.data", Arc::new(model_data_class));

    // the model defaults of the base addon: reading a relational field of a
    // record the null cursor does not know computes its defaults
    let mut ir_default_class = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    install(&mut ir_default_class, Method::new("_get_model_defaults", stub_get_model_defaults));
    registry.set_model("ir.default", Arc::new(ir_default_class));

    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("mail.thread").unwrap();
    Records::new(env, class, ids)
}

/// The four default groups of `_notify_get_recipients_groups`, as the stub of
/// this test returns them.
fn default_groups() -> Value {
    v!([
        v!(["user", "user", vals! {"active": true, "has_button_access": false}]),
        v!(["portal", "portal", vals! {"active": false, "has_button_access": false}]),
        v!(["follower", "follower", vals! {"active": false, "has_button_access": false}]),
        v!(["customer", "customer", vals! {"active": true, "has_button_access": false}]),
    ])
}

#[tokio::test]
async fn test_groups_fillup_adds_the_defaults() {
    let recs = notify_fixture("test_db_mail_thread_5_fillup", &[5]);
    // the customer group arrives without `has_button_access`: the fillup
    // computes it (`_is_thread_message` says True); the other groups carry
    // the value `_notify_get_recipients_groups` already computed and the
    // setdefault keeps it
    let groups = v!([
        v!(["user", "user", vals! {"active": true, "has_button_access": false}]),
        v!(["portal", "portal", vals! {"active": false, "has_button_access": false}]),
        v!(["follower", "follower", vals! {"active": false, "has_button_access": false}]),
        v!(["customer", "customer", vals! {"active": true}]),
    ]);
    let filled = ret_value(
        recs
            .call(
                "_notify_get_recipients_groups_fillup",
                &[groups, v!(11), v!("Sales Order")],
                &Object::new(),
            )
            .await
            .unwrap(),
        "_notify_get_recipients_groups_fillup",
    )
    .unwrap();
    let filled = filled.as_slice().unwrap();
    assert_eq!(filled.len(), 4);
    let user_group = filled[0].as_slice().unwrap();
    assert_eq!(user_group[0], v!("user"));
    let user_data = user_group[2].as_object().unwrap();
    // the defaults were filled up
    assert_eq!(user_data.get("notification_group_name"), Some(&v!("user")));
    assert_eq!(user_data.get("recipients_data"), Some(&v!([])));
    assert_eq!(user_data.get("recipients_ids"), Some(&v!([])));
    assert_eq!(user_data.get("recipients_cc_ids"), Some(&v!([])));
    assert_eq!(user_data.get("recipients_emails"), Some(&v!([])));
    // setdefault keeps the value the groups arrived with
    assert_eq!(user_data.get("has_button_access"), Some(&v!(false)));
    let button = user_data.get("button_access").and_then(Value::as_object).unwrap();
    // the access link of the thread (the model/res_id of the stub message
    // read False on the null cursor, so the thread's own values are used)
    assert_eq!(
        button.get("url"),
        Some(&v!("http://localhost/mail/view?model=mail.thread&res_id=5")),
    );
    assert_eq!(button.get("title"), Some(&v!("View Sales Order")));
    // existing values are kept (setdefault)
    let portal_data = filled[1].as_slice().unwrap()[2].as_object().unwrap();
    assert_eq!(portal_data.get("active"), Some(&v!(false)));
    assert_eq!(portal_data.get("has_button_access"), Some(&v!(false)));
    // the missing keys were filled up with the defaults
    let customer_data = filled[3].as_slice().unwrap()[2].as_object().unwrap();
    assert_eq!(customer_data.get("has_button_access"), Some(&v!(true)), "_is_thread_message says True");
    assert_eq!(customer_data.get("button_access").and_then(Value::as_object).unwrap().get("title"), Some(&v!("View Sales Order")));
}

#[tokio::test]
async fn test_groups_classify_sorts_the_recipients() {
    let recs = notify_fixture("test_db_mail_thread_5_classify", &[5]);
    let recipients = v!([
        vals! {
            "id": 3,
            "active": true,
            "email_normalized": "user@example.com",
            "is_follower": true,
            "is_cc": false,
            "notif": "inbox",
            "type": "user",
            "uid": 2,
            "share": false,
        },
        vals! {
            "id": false,
            "active": true,
            "email_normalized": "customer@example.com",
            "is_follower": false,
            "is_cc": false,
            "notif": "email",
            "type": "customer",
            "uid": false,
            "share": true,
        },
    ]);
    let classified = ret_value(
        recs
            .call(
                "_notify_get_recipients_classify",
                &[v!(11), recipients, v!("Sales Order")],
                &Object::new(),
            )
            .await
            .unwrap(),
        "_notify_get_recipients_classify",
    )
    .unwrap();
    let classified = classified.as_slice().unwrap();
    // the groups without recipients are filtered out (portal and follower are
    // inactive, the user and customer groups got recipients)
    assert_eq!(classified.len(), 2);
    let user_group = classified[0].as_object().unwrap();
    assert_eq!(user_group.get("notification_group_name"), Some(&v!("user")));
    let user_recipients = user_group.get("recipients_data").and_then(Value::as_slice).unwrap();
    assert_eq!(user_recipients.len(), 1, "the internal user goes to the user group");
    assert_eq!(user_recipients[0].as_object().unwrap().get("id"), Some(&v!(3)));
    assert_eq!(user_group.get("recipients_ids"), Some(&v!([3])));
    assert_eq!(user_group.get("recipients_emails"), Some(&v!([])));
    let customer_group = classified[1].as_object().unwrap();
    assert_eq!(customer_group.get("notification_group_name"), Some(&v!("customer")));
    let customer_recipients = customer_group.get("recipients_data").and_then(Value::as_slice).unwrap();
    assert_eq!(customer_recipients.len(), 1, "the email-only recipient falls to the customer group");
    assert_eq!(customer_group.get("recipients_emails"), Some(&v!(["customer@example.com"])));
    assert_eq!(customer_group.get("recipients_ids"), Some(&v!([])));
}

#[test]
fn test_classify_needs_a_known_group_func() {
    // the group func of an override cannot cross the `Value` boundary: the
    // four default predicates travel as their group name
    assert!(notify::GroupFunc::of_value(&v!("user")).is_ok());
    assert!(notify::GroupFunc::of_value(&v!("portal")).is_ok());
    assert!(notify::GroupFunc::of_value(&v!("follower")).is_ok());
    assert!(notify::GroupFunc::of_value(&v!("customer")).is_ok());
    let error = notify::GroupFunc::of_value(&v!("is_vip")).expect_err("an unknown group func is an internal error");
    assert!(format!("{error}").contains("cannot cross the dynamic-call boundary"), "{error}");
    // the predicates match the recipient dicts like the Python lambdas
    let user = vals! {"type": "user", "is_follower": false};
    assert!(notify::GroupFunc::of_value(&v!("user")).unwrap().matches(&user));
    assert!(!notify::GroupFunc::of_value(&v!("portal")).unwrap().matches(&user));
    assert!(!notify::GroupFunc::of_value(&v!("follower")).unwrap().matches(&user));
    assert!(notify::GroupFunc::of_value(&v!("customer")).unwrap().matches(&user));
}

#[tokio::test]
async fn test_extra_notifications_excludes_falsy_ids_and_unknown_types() {
    // the fields of the stub message read False on the null cursor: msg_type
    // matches none of the Python sets, so the answer is the empty set
    let recs = notify_fixture("test_db_mail_thread_5_extra", &[]);
    let recipients = v!([
        vals! {"id": 3, "active": true, "notif": "inbox"},
        vals! {"id": 4, "active": true, "notif": "email"},
        vals! {"id": false, "active": true, "notif": "email"},
    ]);
    let ret = ret_value(
        recs
            .call("_notify_get_recipients_for_extra_notifications", &[v!(11), recipients], &Object::new())
            .await
            .unwrap(),
        "_notify_get_recipients_for_extra_notifications",
    )
    .unwrap();
    assert_eq!(ret, v!([]));
}

#[tokio::test]
async fn test_extra_notifications_keeps_the_inbox_recipients_of_a_comment() {
    // message_type = 'comment': the inbox recipients survive, the falsy id
    // (email-only) is not a partner notification
    let recs = notify_fixture("test_db_mail_thread_5_extra_comment", &[]);
    let message = recs.env().model("mail.message").browse(Id::Db(11));
    message.set("message_type", "comment").await.unwrap();
    let recipients = v!([
        vals! {"id": 3, "active": true, "notif": "inbox"},
        vals! {"id": 4, "active": true, "notif": "inbox"},
        vals! {"id": false, "active": true, "notif": "email"},
    ]);
    let ret = ret_value(
        recs
            .call("_notify_get_recipients_for_extra_notifications", &[v!(11), recipients], &Object::new())
            .await
            .unwrap(),
        "_notify_get_recipients_for_extra_notifications",
    )
    .unwrap();
    assert_eq!(ret, v!([3, 4]), "the comment keeps every real partner");
}
