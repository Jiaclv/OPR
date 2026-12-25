//! Tests of the mail thread controller unit: the route table against the
//! Python decorators, the `@store_handler` registration data, and the pure
//! logic of the helpers (parameter filters, id crossings, store shapes on a
//! null-cursor environment).

use std::sync::Arc;

use odoo_orm::environments::Environment;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_http::routing_map::{Auth, RouteType};

use crate::tools::discuss::fields::{FieldFn, Fields, RelationParams};

use super::shared;
use super::*;

/// The routes of the unit, in the Python file order, against the Python
/// decorators.
#[test]
fn defs_route_metadata() {
    let routes = defs();
    let get = |path: &str| routes.iter().find(|route| route.path == path);

    // thread.py — @mail_route(...) = @route(...) @add_guest_to_context
    // @mail_route("/mail/thread/recipients", methods=["POST"], type="jsonrpc", auth="user")
    let route = get("/mail/thread/recipients").expect("recipients route");
    assert_eq!(route.methods, &["POST"]);
    assert!(matches!(route.type_, RouteType::JsonRpc));
    assert!(matches!(route.auth, Auth::User));
    assert_eq!(route.cors, None);
    assert!(route.csrf.is_none());
    assert!(matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(false)));

    // @mail_route("/mail/thread/recipients/get_suggested_recipients", methods=["POST"], type="jsonrpc", auth="user")
    let route = get("/mail/thread/recipients/get_suggested_recipients").expect("suggested recipients route");
    assert_eq!(route.methods, &["POST"]);
    assert!(matches!(route.auth, Auth::User));

    // @mail_route("/mail/partner/from_email", methods=["POST"], type="jsonrpc", auth="user")
    let route = get("/mail/partner/from_email").expect("partner from email route");
    assert_eq!(route.methods, &["POST"]);
    assert!(matches!(route.auth, Auth::User));

    // @mail_route("/mail/read_subscription_data", methods=["POST"], type="jsonrpc", auth="user")
    let route = get("/mail/read_subscription_data").expect("read subscription route");
    assert_eq!(route.methods, &["POST"]);
    assert!(matches!(route.auth, Auth::User));

    // @mail_route("/mail/message/post", methods=["POST"], type="jsonrpc", auth="public")
    let route = get("/mail/message/post").expect("message post route");
    assert_eq!(route.methods, &["POST"]);
    assert!(matches!(route.auth, Auth::Public));

    // @mail_route("/mail/message/update_content", methods=["POST"], type="jsonrpc", auth="public")
    let route = get("/mail/message/update_content").expect("update content route");
    assert_eq!(route.methods, &["POST"]);
    assert!(matches!(route.auth, Auth::Public));

    // @mail_route("/mail/thread/unsubscribe", methods=["POST"], type="jsonrpc", auth="user")
    let route = get("/mail/thread/unsubscribe").expect("unsubscribe route");
    assert!(matches!(route.auth, Auth::User));
    // @mail_route("/mail/thread/subscribe", methods=["POST"], type="jsonrpc", auth="user")
    let route = get("/mail/thread/subscribe").expect("subscribe route");
    assert!(matches!(route.auth, Auth::User));

    // websocket.py
    // @route() — the parent route options: type="jsonrpc", auth="public", cors="*"
    let route = get("/websocket/peek_notifications").expect("peek notifications override");
    // @route() inherits the parent's method list
    assert_eq!(route.methods, &[] as &[&str]);
    assert!(matches!(route.type_, RouteType::JsonRpc));
    assert!(matches!(route.auth, Auth::Public));
    assert_eq!(route.cors, Some("*"));
    // @route("/websocket/update_bus_presence", type="jsonrpc", auth="public", cors="*")
    // — the decorator declares no method
    let route = get("/websocket/update_bus_presence").expect("update bus presence route");
    assert_eq!(route.methods, &[] as &[&str]);
    assert!(matches!(route.type_, RouteType::JsonRpc));
    assert!(matches!(route.auth, Auth::Public));
    assert_eq!(route.cors, Some("*"));

    // discuss/channel.py — ChannelController
    // @mail_route("/discuss/channel/update_avatar", methods=["POST"], type="jsonrpc")
    // — no auth: the default 'user'
    let route = get("/discuss/channel/update_avatar").expect("avatar update route");
    assert_eq!(route.methods, &["POST"]);
    assert!(matches!(route.type_, RouteType::JsonRpc));
    assert!(matches!(route.auth, Auth::User));
    // @mail_route("/discuss/channel/mark_as_read", methods=["POST"], type="jsonrpc", auth="public")
    let route = get("/discuss/channel/mark_as_read").expect("mark as read route");
    assert!(matches!(route.auth, Auth::Public));
    // @mail_route("/discuss/channel/set_new_message_separator", ..., auth="public")
    let route = get("/discuss/channel/set_new_message_separator").expect("separator route");
    assert!(matches!(route.auth, Auth::Public));
    // @mail_route("/discuss/channel/notify_typing", ..., auth="public")
    let route = get("/discuss/channel/notify_typing").expect("notify typing route");
    assert!(matches!(route.auth, Auth::Public));
    // @mail_route("/discuss/channel/attachments", ..., auth="public", readonly=True)
    let route = get("/discuss/channel/attachments").expect("load attachments route");
    assert!(matches!(route.auth, Auth::Public));
    assert!(matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(true)));
    // @mail_route("/discuss/channel/sub_channel/create", ..., auth="public")
    let route = get("/discuss/channel/sub_channel/create").expect("sub channel create route");
    assert!(matches!(route.auth, Auth::Public));
    // @mail_route("/discuss/channel/sub_channel/fetch", ..., auth="public")
    let route = get("/discuss/channel/sub_channel/fetch").expect("sub channel fetch route");
    assert!(matches!(route.auth, Auth::Public));
    // @mail_route("/discuss/channel/sub_channel/delete", ..., auth="user")
    let route = get("/discuss/channel/sub_channel/delete").expect("sub channel delete route");
    assert!(matches!(route.auth, Auth::User));
    // @mail_route("/discuss/channel/remove_member", ..., auth="public")
    let route = get("/discuss/channel/remove_member").expect("remove member route");
    assert!(matches!(route.auth, Auth::Public));
    // @mail_route("/discuss/channel/member/resend_invitation", ..., auth="user")
    let route = get("/discuss/channel/member/resend_invitation").expect("resend invitation route");
    assert!(matches!(route.auth, Auth::User));
    // @mail_route("/discuss/channel/member/set_role", ..., auth="public")
    let route = get("/discuss/channel/member/set_role").expect("set role route");
    assert!(matches!(route.auth, Auth::Public));

    // discuss/gif.py — plain @route, no mail_route (no guest context)
    // @route("/discuss/gif/search", type="jsonrpc", auth="user", readonly=True)
    let route = get("/discuss/gif/search").expect("gif search route");
    assert!(matches!(route.type_, RouteType::JsonRpc));
    assert!(matches!(route.auth, Auth::User));
    assert!(matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(true)));
    assert_eq!(route.methods, &[] as &[&str]);
    // @route("/discuss/gif/categories", type="jsonrpc", auth="user", readonly=True)
    let route = get("/discuss/gif/categories").expect("gif categories route");
    assert!(matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(true)));
    // @route("/discuss/gif/add_favorite", type="jsonrpc", auth="user")
    let route = get("/discuss/gif/add_favorite").expect("gif add favorite route");
    assert!(matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(false)));
    // @route("/discuss/gif/favorites", type="jsonrpc", auth="user", readonly=True)
    let route = get("/discuss/gif/favorites").expect("gif favorites route");
    assert!(matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(true)));
    // @route("/discuss/gif/remove_favorite", type="jsonrpc", auth="user")
    let route = get("/discuss/gif/remove_favorite").expect("gif remove favorite route");
    assert!(matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(false)));

    // discuss/public_page.py — two paths per chat/meet decorator
    for path in [
        "/chat/<string:create_token>",
        "/chat/<string:create_token>/<string:channel_name>",
        "/meet/<string:create_token>",
        "/meet/<string:create_token>/<string:channel_name>",
    ] {
        let route = get(path).unwrap_or_else(|| panic!("missing route {path}"));
        assert_eq!(route.methods, &["GET"], "{path}");
        assert!(matches!(route.type_, RouteType::Http), "{path}");
        assert!(matches!(route.auth, Auth::Public), "{path}");
    }
    // @mail_route("/chat/<int:channel_id>/<string:invitation_token>", methods=["GET"], type="http", auth="public")
    let route = get("/chat/<int:channel_id>/<string:invitation_token>").expect("invitation route");
    assert!(matches!(route.auth, Auth::Public));
    // @mail_route("/discuss/channel/<int:channel_id>", methods=["GET"], type="http", auth="public")
    let route = get("/discuss/channel/<int:channel_id>").expect("discuss channel page route");
    assert!(matches!(route.auth, Auth::Public));
    // @mail_route("/discuss", methods=["GET"], type="http", auth="public")
    let route = get("/discuss").expect("discuss public route");
    assert!(matches!(route.auth, Auth::Public));

    // the file order: thread.py, webmanifest.py (no route), websocket.py,
    // discuss/channel.py, discuss/gif.py, discuss/messaging_menu.py (no
    // route), discuss/public_page.py
    let paths: Vec<&str> = routes.iter().map(|route| route.path).collect();
    assert_eq!(
        paths,
        vec![
            "/mail/thread/recipients",
            "/mail/thread/recipients/get_suggested_recipients",
            "/mail/partner/from_email",
            "/mail/read_subscription_data",
            "/mail/message/post",
            "/mail/message/update_content",
            "/mail/thread/unsubscribe",
            "/mail/thread/subscribe",
            "/websocket/peek_notifications",
            "/websocket/update_bus_presence",
            "/discuss/channel/update_avatar",
            "/discuss/channel/mark_as_read",
            "/discuss/channel/set_new_message_separator",
            "/discuss/channel/notify_typing",
            "/discuss/channel/attachments",
            "/discuss/channel/sub_channel/create",
            "/discuss/channel/sub_channel/fetch",
            "/discuss/channel/sub_channel/delete",
            "/discuss/channel/remove_member",
            "/discuss/channel/member/resend_invitation",
            "/discuss/channel/member/set_role",
            "/discuss/gif/search",
            "/discuss/gif/categories",
            "/discuss/gif/add_favorite",
            "/discuss/gif/favorites",
            "/discuss/gif/remove_favorite",
            "/chat/<string:create_token>",
            "/chat/<string:create_token>/<string:channel_name>",
            "/meet/<string:create_token>",
            "/meet/<string:create_token>/<string:channel_name>",
            "/chat/<int:channel_id>/<string:invitation_token>",
            "/discuss/channel/<int:channel_id>",
            "/discuss",
        ]
    );
}

/// The `@store_handler` registration data of the unit: the fetch names and
/// function names of the Python decorators, in the class-body order, with
/// valid audiences and the `store_` prefix `store_handler_registry.add`
/// asserts.
#[test]
fn store_handler_specs_match_the_python_decorators() {
    let specs = store_handler_specs();
    let find = |name: &str| {
        specs
            .iter()
            .find(|(fetch_name, _, _, _)| *fetch_name == name)
            .unwrap_or_else(|| panic!("missing store handler {name}"))
    };

    // webclient.py — @store_handler(name, audience="everyone") / default audience
    assert_eq!(
        find("mail.thread"),
        &("mail.thread", "store_mail_thread", "everyone", true),
        "webclient.py:45"
    );
    assert_eq!(find("init_messaging"), &("init_messaging", "store_init_messaging", "everyone", true));
    assert_eq!(find("res.partner"), &("res.partner", "store_get_res_partner", "everyone", true));
    assert_eq!(find("res.users"), &("res.users", "store_get_res_users", "everyone", true));
    assert_eq!(find("mail.activity"), &("mail.activity", "store_get_mail_activity", "internal", true));
    assert_eq!(
        find("/mail/poll_option/votes"),
        &("/mail/poll_option/votes", "store_poll_option_votes", "everyone", true)
    );
    assert_eq!(find("failures"), &("failures", "store_get_failures", "internal", true));
    // @store_handler("/mail/thread/messages", audience="everyone", readonly=False)
    assert_eq!(
        find("/mail/thread/messages"),
        &("/mail/thread/messages", "store_get_thread_messages", "everyone", false)
    );
    assert_eq!(
        find("systray_get_activities"),
        &("systray_get_activities", "store_systray_get_activities", "internal", true)
    );
    assert_eq!(
        find("mail.canned.response"),
        &("mail.canned.response", "store_mail_canned_response", "internal", true)
    );
    assert_eq!(find("avatar_card"), &("avatar_card", "store_avatar_card", "internal", true));

    // discuss/channel.py
    assert_eq!(
        find("has_hidden_channels"),
        &("has_hidden_channels", "store_has_hidden_channels", "everyone", true)
    );
    assert_eq!(
        find("discuss.channel"),
        &("discuss.channel", "store_add_discuss_channel_to_context", "everyone", true)
    );
    assert_eq!(
        find("/discuss/channel/members"),
        &("/discuss/channel/members", "store_get_discuss_channel_members", "everyone", true)
    );
    // @store_handler("/discuss/channel/favorite", audience="everyone", readonly=False)
    assert_eq!(
        find("/discuss/channel/favorite"),
        &("/discuss/channel/favorite", "store_set_discuss_channel_favorite", "everyone", false)
    );
    assert_eq!(
        find("/discuss/channel/meeting_to_group_chat"),
        &(
            "/discuss/channel/meeting_to_group_chat",
            "store_convert_meeting_to_group_chat",
            "everyone",
            false
        )
    );
    assert_eq!(
        find("/discuss/channel/messages"),
        &("/discuss/channel/messages", "store_get_discuss_channel_messages", "everyone", false)
    );
    assert_eq!(
        find("/discuss/channel/pin"),
        &("/discuss/channel/pin", "store_set_discuss_channel_pin", "everyone", false)
    );
    assert_eq!(
        find("/discuss/get_or_create_chat"),
        &("/discuss/get_or_create_chat", "store_get_or_create_chat", "everyone", false)
    );
    assert_eq!(
        find("/discuss/create_channel"),
        &("/discuss/create_channel", "store_create_channel", "everyone", false)
    );
    assert_eq!(
        find("/discuss/channel/add_members"),
        &("/discuss/channel/add_members", "store_discuss_channel_add_members", "everyone", false)
    );
    assert_eq!(
        find("/discuss/create_group"),
        &("/discuss/create_group", "store_create_group", "everyone", false)
    );

    // discuss/messaging_menu.py (initialize_counters has no own decorator
    // here: the registration of the parent applies)
    assert_eq!(
        find("/mail/messaging_menu/discuss.channel/load_more"),
        &(
            "/mail/messaging_menu/discuss.channel/load_more",
            "store_messaging_menu_discuss_channel_load_more",
            "everyone",
            true
        )
    );
    assert_eq!(
        find("/mail/messaging_menu/get_most_popular_channels"),
        &(
            "/mail/messaging_menu/get_most_popular_channels",
            "store_messaging_menu_get_most_popular_channels",
            "everyone",
            true
        )
    );

    // the invariants of `store_handler_registry.add`: no duplicate fetch name
    // and `store_`-prefixed function names
    let mut names: Vec<&str> = specs.iter().map(|(name, _, _, _)| *name).collect();
    names.sort_unstable();
    let duplicates = names.windows(2).filter(|pair| pair[0] == pair[1]).count();
    assert_eq!(duplicates, 0, "duplicate store handler names");
    for (name, func_name, audience, _readonly) in &specs {
        assert!(func_name.starts_with("store_"), "{name}");
        assert!(
            matches!(*audience, "everyone" | "logged_in" | "internal"),
            "invalid audience {audience:?} for {name}"
        );
    }
}

/// `int(value)` on the shapes the routes carry.
#[test]
fn py_int_matches_python() {
    assert_eq!(shared::py_int(&Value::Int(42)).unwrap(), 42);
    assert_eq!(shared::py_int(&Value::from("42")).unwrap(), 42);
    assert_eq!(shared::py_int(&Value::Bool(true)).unwrap(), 1);
    assert_eq!(shared::py_int(&Value::from(2.5)).unwrap(), 2);
    // `int("abc")` raises
    assert!(shared::py_int(&Value::from("abc")).is_err());
    assert!(shared::py_int(&Value::Null).is_err());
}

/// `**{key: value for key, value in kwargs.items() if key in allowed}`.
#[test]
fn filter_kwargs_keeps_the_allowed_keys() {
    let kwargs = vals! {"mode": "read", "token": "abc", "other": 1};
    let allowed = v!(["mode", "token"]);
    let filtered = shared::filter_kwargs(&kwargs, &allowed);
    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered.get("mode"), Some(&v!("read")));
    assert_eq!(filtered.get("token"), Some(&v!("abc")));
    assert!(filtered.get("other").is_none());
    // a non-list `allowed` (a bare name) matches only itself
    let filtered = shared::filter_kwargs(&kwargs, &v!("other"));
    assert_eq!(filtered.len(), 1);
    assert!(filtered.get("other").is_some());
}

/// The route parameters minus the names the endpoint binds itself.
#[test]
fn without_keys_drops_the_bound_names() {
    let kwargs = vals! {"thread_model": "x", "thread_id": 1, "post_data": v!({}), "context": v!({}), "canned_response_ids": v!([1])};
    let rest = shared::without_keys(&kwargs, &["thread_model", "thread_id", "post_data", "context"]);
    assert_eq!(rest.len(), 1);
    assert!(rest.get("canned_response_ids").is_some());
}

/// The record ids a dynamic-call value stands for, and the `str()` of a
/// record id as a dict key.
#[test]
fn ids_of_and_record_dict_key() {
    assert_eq!(shared::ids_of(&Value::Int(3)), vec![Id::Db(3)]);
    assert_eq!(
        shared::ids_of(&v!([1, 2])),
        vec![Id::Db(1), Id::Db(2)]
    );
    assert!(shared::ids_of(&Value::Bool(false)).is_empty());
    assert!(shared::ids_of(&Value::Null).is_empty());
    assert_eq!(shared::record_dict_key(&Id::Db(7)), "7");
}

/// Python `recordset_a <= recordset_b` — the subset comparison of the
/// channel messages handler (`discuss_channel::recordset_is_subset`).
#[test]
fn recordset_is_subset() {
    let registry = test_registry(&["mail.message"]);
    let env = Environment::detached(Arc::new(registry));
    let a = env.model("mail.message").browse(vec![Id::Db(1), Id::Db(2)]);
    let b = env.model("mail.message").browse(vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
    let c = env.model("mail.message").browse(vec![Id::Db(4)]);
    assert!(super::discuss_channel::recordset_is_subset(&a, &b));
    assert!(!super::discuss_channel::recordset_is_subset(&b, &a));
    assert!(super::discuss_channel::recordset_is_subset(&a, &a));
    assert!(!super::discuss_channel::recordset_is_subset(&a, &c));
}

/// `isinstance(records, request.env.registry["mail.thread"])` — the closure
/// of the `_inherit` chains of the registry compositions.
#[test]
fn class_inherits_model_walks_the_chain() {
    use odoo_orm::addon::ModelDef;

    /// One model definition of the fixture (`_name`, `_inherit`).
    struct ChainDef(&'static str, Vec<&'static str>);
    impl ModelDef for ChainDef {
        fn module(&self) -> &'static str {
            "test"
        }
        fn meta(&self) -> odoo_orm::model_class::ModelMeta {
            let mut meta = odoo_orm::model_class::ModelMeta::new(self.0);
            meta.inherit = self.1.iter().map(|name| name.to_string()).collect();
            meta
        }
    }

    let mut registry = odoo_orm::registry::Registry::init("test_db_chain", Vec::new());
    let mut class = ModelClass::new("discuss.channel", ModelMeta::new("discuss.channel"));
    class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
    registry.set_model("discuss.channel", Arc::new(class));
    let mut thread_class = ModelClass::new("x.model", ModelMeta::new("x.model"));
    thread_class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
    registry.set_model("x.model", Arc::new(thread_class));
    // the compositions: discuss.channel -> (nothing), x.model -> mail.thread
    registry
        .models_meta()
        .insert("discuss.channel".to_string(), odoo_orm::model_classes::ModelComposition::default());
    let mut thread_composition = odoo_orm::model_classes::ModelComposition::default();
    thread_composition.defs.push(Arc::new(ChainDef("x.model", vec!["mail.thread"])));
    registry
        .models_meta()
        .insert("x.model".to_string(), thread_composition);
    let env = Environment::detached(Arc::new(registry));
    // a model whose definitions inherit mail.thread is an instance of it
    assert!(shared::class_inherits_model(&env, "x.model", "mail.thread"));
    // a plain model is not
    assert!(!shared::class_inherits_model(&env, "discuss.channel", "mail.thread"));
    // a model is an instance of itself
    assert!(shared::class_inherits_model(&env, "discuss.channel", "discuss.channel"));
    // unknown models are not
    assert!(!shared::class_inherits_model(&env, "nope.model", "mail.thread"));
}

/// A registry with the given model names, each with an `id` field.
fn test_registry(model_names: &[&str]) -> odoo_orm::registry::Registry {
    let mut registry = odoo_orm::registry::Registry::init("test_db_thread_ctl", Vec::new());
    for name in model_names {
        let mut class = ModelClass::new(*name, ModelMeta::new(*name));
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        registry.set_model(name, Arc::new(class));
    }
    registry
}

thread_local! {
    /// The attrs the `_store_*_fields` mock writes (read at call time).
    static STORE_FIELD_MOCK_EXTRAS: std::cell::RefCell<Vec<(&'static str, Value)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// One `_store_*_fields` mock: the dynamic-call body the real methods have
/// (the field list crosses as its token; the mock writes the plain attrs of
/// [`STORE_FIELD_MOCK_EXTRAS`]).
fn store_fields_mock<'a>(
    _recs: &'a Records,
    args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut odoo_orm::method::MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let field_list = crate::tools::discuss::FieldList::from_value(
            args.first().expect("the field list token"),
        )
        .expect("a field list token");
        let extra = STORE_FIELD_MOCK_EXTRAS.with(|extras| extras.borrow().clone());
        for (key, value) in extra {
            field_list
                .attr(key, crate::tools::discuss::AttrValue::Static(value), None, false, false)
                .await?;
        }
        Ok(Ret::None)
    })
}

/// Register a `_store_*_fields` mock on the model of the registry.
fn register_store_fields_mock(
    registry: &mut odoo_orm::registry::Registry,
    model: &str,
    method_name: &'static str,
    extra: Vec<(&'static str, Value)>,
) {
    STORE_FIELD_MOCK_EXTRAS.with(|extras| *extras.borrow_mut() = extra);
    let registered = registry.get_model(model).expect("model registered");
    let mut class = ModelClass::new(registered.name.clone(), registered.meta.clone());
    class.fields = registered.fields.clone();
    class.methods.insert(
        method_name.to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new(method_name, store_fields_mock)])),
    );
    registry.set_model(model, Arc::new(class));
}

/// `Store().add(thread, self._store_thread_follow_fields, as_thread=True)` —
/// the store of the subscribe / unsubscribe routes: the field callable goes
/// through `FieldList.from_method` (the token round trip) and the result is
/// keyed as `mail.thread`.
///
/// The `multi_thread` flavor is required by `registry::block_on` inside
/// `store_as_dict` (`block_in_place` panics on the current-thread runtime).
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn store_thread_follow_builds_the_thread_entry() {
    let mut registry = test_registry(&["x.doc"]);
    let mut class = ModelClass::new("x.doc", ModelMeta::new("x.doc"));
    class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
    class.fields.insert("name".to_string(), odoo_orm::fields::FieldDef::char("name"));
    registry.set_model("x.doc", Arc::new(class));
    register_store_fields_mock(
        &mut registry,
        "x.doc",
        "_store_thread_fields",
        vec![("followers_count", v!(2))],
    );
    let env = Environment::null_cursor(Arc::new(registry));
    let thread = env.model("x.doc").browse(Id::Db(11));

    let store = store_thread_follow(&thread).await.unwrap();
    // `store_as_dict` injects the store version (`pg_current_snapshot()`),
    // which a null cursor cannot answer; the aggregation alone is the seam
    // under test here
    let data = store._build_result(false).await.unwrap();
    let expected = Value::from_pairs([(
        "mail.thread",
        Value::from_vec([Value::from_pairs([
            ("id", v!(11)),
            ("model", v!("x.doc")),
            ("followers_count", v!(2)),
        ])]),
    )]);
    assert_eq!(data.py_eq(&expected), true, "store data: {}", data.py_repr());
}

/// The resolve lambdas of the channel handlers — `res.one("channel",
/// "_store_channel_fields", value=resolve_channel)` via
/// [`shared::one_with_value`], and `res.many(name, [], value=<ids>)` via
/// [`shared::many_with_ids_value`]. See `store_thread_follow_...` for the
/// `multi_thread` note.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn resolve_one_and_many_write_the_data_shapes() {
    let mut registry = test_registry(&["discuss.channel"]);
    let mut class = ModelClass::new("discuss.channel", ModelMeta::new("discuss.channel"));
    class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
    class.fields.insert("name".to_string(), odoo_orm::fields::FieldDef::char("name"));
    registry.set_model("discuss.channel", Arc::new(class));
    register_store_fields_mock(
        &mut registry,
        "discuss.channel",
        "_store_channel_fields",
        vec![("name", v!("general"))],
    );
    let env = Environment::null_cursor(Arc::new(registry));
    let channel = env.model("discuss.channel").browse(Id::Db(5));

    // `store.resolve_data_request(lambda res: res.one("channel",
    //  "_store_channel_fields", value=resolve_channel))`
    let store = crate::tools::discuss::Store::new(None, None, None, None).await.unwrap();
    store.set_data_id(v!(7));
    let fields = Fields::Fn(FieldFn::new(move |res| {
        let res = res.clone();
        let channel = channel.clone();
        Box::pin(async move {
            let shared_parts = res.shared_handle()?;
            shared::one_with_value(
                &shared_parts,
                &res,
                "channel",
                &channel,
                Fields::Method("_store_channel_fields".to_string()),
                &RelationParams::default(),
            )
            .await
        })
    }));
    store.resolve_data_request(Some(fields), None).await.unwrap();
    let data = store._build_result(false).await.unwrap();
    let expected = Value::from_pairs([
        (
            "DataResponse",
            Value::from_vec([Value::from_pairs([
                ("id", v!(7)),
                ("_resolve", Value::Bool(true)),
                ("channel", v!(5)),
            ])]),
        ),
        (
            "discuss.channel",
            Value::from_vec([Value::from_pairs([("id", v!(5)), ("name", v!("general"))])]),
        ),
    ]);
    assert_eq!(data.py_eq(&expected), true, "one: {}", data.py_repr());

    // `store.add_global_values(lambda res: res.many("most_popular_channels",
    //  [], value=channels.ids))`
    let store = crate::tools::discuss::Store::new(None, None, None, None).await.unwrap();
    let fields = Fields::Fn(FieldFn::new(|res| {
        let res = res.clone();
        let ids = v!([3, 1, 2]);
        Box::pin(async move {
            shared::many_with_ids_value(&res, "most_popular_channels", ids, &RelationParams::default()).await
        })
    }));
    store.add_global_values(Some(fields), Object::new()).await.unwrap();
    let data = store._build_result(false).await.unwrap();
    let expected =
        Value::from_pairs([("Store", Value::from_pairs([("most_popular_channels", v!([3, 1, 2]))]))]);
    assert_eq!(data.py_eq(&expected), true, "many: {}", data.py_repr());
}

/// `_can_edit_message(cls, message)` — the author flag of the message or the
/// `_is_admin` fallback.
#[tokio::test]
async fn can_edit_message_reads_the_author_flag_or_the_admin_group() {
    let mut registry = test_registry(&["mail.message", "res.users"]);
    let mut message = ModelClass::new("mail.message", ModelMeta::new("mail.message"));
    message.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
    message.fields.insert(
        "is_current_user_or_guest_author".to_string(),
        odoo_orm::fields::FieldDef::boolean("is_current_user_or_guest_author"),
    );
    registry.set_model("mail.message", Arc::new(message));
    let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
    users.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
    users.methods.insert(
        "_is_admin".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_is_admin", |_recs, _args, _kwargs, _cx| {
            Box::pin(async { Ok(Ret::Value(v!(true))) })
        })])),
    );
    registry.set_model("res.users", Arc::new(users));
    let env = Environment::null_cursor(Arc::new(registry));
    // the author flag in the cache decides, whatever `_is_admin` answers
    let author = env.model("mail.message").browse(Id::Db(1));
    author
        .update_cache(vals! {"is_current_user_or_guest_author": Value::Bool(true)}, false)
        .await
        .unwrap();
    let non_author = env.model("mail.message").browse(Id::Db(2));
    non_author
        .update_cache(vals! {"is_current_user_or_guest_author": Value::Bool(false)}, false)
        .await
        .unwrap();
    assert!(_can_edit_message(&env, &author).await.unwrap());
    // a non-author message is editable for an admin
    assert!(_can_edit_message(&env, &non_author).await.unwrap());
}

