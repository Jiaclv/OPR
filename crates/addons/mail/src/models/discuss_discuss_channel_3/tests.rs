//! Tests of the `discuss_channel.py:1586-2181` port (unit
//! mail-mdl-discuss_discuss_channel_3).

use std::sync::{Arc, Mutex};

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
            "_broadcast",
            "set_message_pin",
            "_find_or_create_member_for_self",
            "_find_or_create_persona_for_channel",
            "_store_target",
            "_store_rtc_update_fields",
            "_store_channel_fields",
            "action_view_recordings",
            "_get_or_create_chat",
            "_allow_invite_by_email",
            "_types_allowing_seen_infos",
            "_types_allowing_unfollow",
            "_member_based_naming_channel_types",
            "_lazy_load_members_channel_types",
            "channel_rename",
            "channel_change_description",
            "channel_join",
            "open_chat_window_action",
            "_create_channel",
            "_create_group",
            "_create_sub_channel",
            "_get_last_messages",
            "_get_last_needaction_messages",
            "_clean_empty_message",
            "_store_message_update_extra_fields",
            "_store_open_chat_window_fields",
            "execute_command_help",
            "_execute_command_help_message_extra",
            "execute_command_who",
            "web_read_group",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("_get_or_create_chat").model);
    assert!(flags_of("_create_channel").model);
    assert!(flags_of("_create_group").model);
    assert!(flags_of("web_read_group").model);
    // no decorator on the other methods
    assert!(!flags_of("_broadcast").model);
    assert!(!flags_of("set_message_pin").model);
    assert!(!flags_of("channel_rename").model);
    assert!(!flags_of("_get_last_messages").model);
    assert!(!flags_of("execute_command_help").model);
    assert!(!flags_of("_execute_command_help_message_extra").model);
}

// ---------------------------------------------------------------------------
// The channel-type helpers (discuss_channel.py:1877-1895): constant tables.
// ---------------------------------------------------------------------------

fn empty_channel_fixture(db: &str) -> Records {
    let registry = channel_registry(db);
    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("discuss.channel").unwrap();
    Records::new(env, class, ())
}

fn channel_registry(db: &str) -> Registry {
    let mut registry = Registry::init(db, Vec::new());
    let mut class = ModelClass::new("discuss.channel", ModelMeta::new("discuss.channel"));
    for method in DiscussChannelMethods.methods() {
        install(&mut class, method);
    }
    registry.set_model("discuss.channel", Arc::new(class));
    registry.set_model(
        "discuss.channel.member",
        Arc::new(ModelClass::new("discuss.channel.member", ModelMeta::new("discuss.channel.member"))),
    );
    registry.set_model("mail.message", Arc::new(ModelClass::new("mail.message", ModelMeta::new("mail.message"))));
    registry.set_model("mail.guest", Arc::new(ModelClass::new("mail.guest", ModelMeta::new("mail.guest"))));
    registry.set_model("res.users", Arc::new(ModelClass::new("res.users", ModelMeta::new("res.users"))));
    registry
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

#[tokio::test]
async fn test_channel_type_helper_tables() {
    // discuss_channel.py:1877-1895
    let recs = empty_channel_fixture("test_db_discuss_channel_3_types");
    let seen_infos = recs.call("_types_allowing_seen_infos", &[], &Object::new()).await.unwrap();
    assert_eq!(ret_value(seen_infos, "types").unwrap(), v!(["chat", "group"]));
    let unfollow = recs.call("_types_allowing_unfollow", &[], &Object::new()).await.unwrap();
    assert_eq!(ret_value(unfollow, "types").unwrap(), v!(["channel", "group"]));
    let naming = recs.call("_member_based_naming_channel_types", &[], &Object::new()).await.unwrap();
    assert_eq!(ret_value(naming, "types").unwrap(), v!(["group"]));
    let lazy = recs.call("_lazy_load_members_channel_types", &[], &Object::new()).await.unwrap();
    assert_eq!(ret_value(lazy, "types").unwrap(), v!(["channel", "group"]));
}

#[tokio::test]
async fn test_execute_command_help_message_extra_html() {
    // discuss_channel.py:2109-2121 — the Markup pieces are pre-rendered
    let recs = empty_channel_fixture("test_db_discuss_channel_3_extra");
    let extra = ret_value(
        recs.call("_execute_command_help_message_extra", &[], &Object::new()).await.unwrap(),
        "extra",
    )
    .unwrap();
    let text = extra.to_string();
    assert!(text.starts_with("<br><br><b>@username</b> to mention someone"), "{text}");
    assert!(text.contains("<br><b>/command</b> to run a command"), "{text}");
    assert!(text.ends_with("<b>:emoji:</b> to insert an emoji"), "{text}");
}

// ---------------------------------------------------------------------------
// `_store_target` (discuss_channel.py:1674): the `(self, None)` pair.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_store_target_pair() {
    let recs = empty_channel_fixture("test_db_discuss_channel_3_target");
    // an empty recordset: `(False, None)`
    let target = ret_value(recs.call("_store_target", &[], &Object::new()).await.unwrap(), "target").unwrap();
    assert_eq!(target, v!([false, null]));
    // a singleton travels as its id
    let one = recs.browse(7);
    let target = ret_value(one.call("_store_target", &[], &Object::new()).await.unwrap(), "target").unwrap();
    assert_eq!(target, v!([7, null]));
}

// ---------------------------------------------------------------------------
// `_get_last_messages` on an empty recordset (discuss_channel.py:2012-2014):
// no query at all.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_last_messages_empty_returns_empty_messages() {
    let recs = empty_channel_fixture("test_db_discuss_channel_3_last");
    for method in ["_get_last_messages", "_get_last_needaction_messages"] {
        let ret = recs.call(method, &[], &Object::new()).await.unwrap();
        let Ret::Records(messages) = ret else {
            panic!("{method} should return the empty mail.message recordset");
        };
        assert_eq!(messages.model_name(), "mail.message");
        assert!(messages.is_empty());
    }
}

// ---------------------------------------------------------------------------
// `web_read_group` (discuss_channel.py:2144): the "None" group of
// `discuss_category_id` opens initially; everything else passes through.
// ---------------------------------------------------------------------------

/// The kwargs the base `web_read_group` stub received.
static WEB_READ_GROUP_CALLS: Mutex<Vec<(Vec<Value>, Object)>> = Mutex::new(Vec::new());

odoo_orm::method! {
    /// The `web_read_group` of the `base` class (web/models/models.py) the
    /// super call of the discuss.channel override goes through: records its
    /// arguments and returns them as a value.
    async fn stub_web_read_group(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        WEB_READ_GROUP_CALLS.lock().unwrap().push((args.to_vec(), kwargs.clone()));
        Ok(Ret::Value(v!({"length": 0, "groups": v!([])})))
    }
}

#[tokio::test]
async fn test_web_read_group_injects_the_none_category_group() {
    // the base stub sits below the unit's override in the chain: install it
    // first (install prepends)
    let mut registry = channel_registry("test_db_discuss_channel_3_wrg");
    let mut class = ModelClass::new("discuss.channel", ModelMeta::new("discuss.channel"));
    install(&mut class, Method::new("web_read_group", stub_web_read_group));
    for method in DiscussChannelMethods.methods() {
        install(&mut class, method);
    }
    registry.set_model("discuss.channel", Arc::new(class));
    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("discuss.channel").unwrap();
    let recs = Records::new(env, class, ());

    // grouping on discuss_category_id without opening_info: the "None" group
    // opens with the default unfold limit
    let domain = v!([]);
    let ret = recs
        .call(
            "web_read_group",
            &[domain.clone(), v!(["discuss_category_id"])],
            &vals! {"aggregates": v!(["__count"])},
        )
        .await
        .unwrap();
    assert_eq!(ret_value(ret, "web_read_group").unwrap(), v!({"length": 0, "groups": v!([])}));
    let calls = WEB_READ_GROUP_CALLS.lock().unwrap();
    let (args, kwargs) = calls.last().unwrap();
    // the six positional parameters pass through in order
    assert_eq!(args.len(), 6);
    assert_eq!(args[0], domain);
    assert_eq!(args[1], v!(["discuss_category_id"]));
    assert_eq!(args[2], v!(["__count"]));
    assert_eq!(args[3], Value::Null); // limit
    assert_eq!(args[4], v!(0)); // offset
    assert_eq!(args[5], Value::Null); // order
    // the keyword-only parameters
    assert_eq!(kwargs.get("auto_unfold"), Some(&Value::Bool(false)));
    assert_eq!(
        kwargs.get("opening_info"),
        Some(&v!([Value::Object(vals! {"value": false, "folded": false, "offset": 0, "limit": 80})]))
    );
    assert_eq!(kwargs.get("unfold_read_default_limit"), Some(&v!(80)));
    drop(calls);
    WEB_READ_GROUP_CALLS.lock().unwrap().clear();

    // an explicit opening_info passes through untouched, and another groupby
    // keeps opening_info unset
    recs.call(
        "web_read_group",
        &[v!([]), v!(["name"])],
        &vals! {"opening_info": v!([Value::Object(vals! {"value": 1, "folded": true})])},
    )
    .await
    .unwrap();
    let calls = WEB_READ_GROUP_CALLS.lock().unwrap();
    let (_args, kwargs) = calls.last().unwrap();
    assert_eq!(
        kwargs.get("opening_info"),
        Some(&v!([Value::Object(vals! {"value": 1, "folded": true})]))
    );
    drop(calls);
    WEB_READ_GROUP_CALLS.lock().unwrap().clear();
    recs.call("web_read_group", &[v!([]), v!(["name"])], &Object::new()).await.unwrap();
    let calls = WEB_READ_GROUP_CALLS.lock().unwrap();
    let (_args, kwargs) = calls.last().unwrap();
    assert_eq!(kwargs.get("opening_info"), Some(&Value::Null));
}
