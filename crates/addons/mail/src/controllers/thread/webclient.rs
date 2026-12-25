//! Port of `odoo/addons/mail/controllers/webclient.py` (unit mail-ctl-thread):
//! `class WebclientController(ThreadController)` — generic store handlers for
//! the web client.
//!
//! The `@store_handler` methods are the `store_*` functions below; their
//! registration data (fetch name, function name, audience, readonly — the
//! arguments of the Python decorator) is listed by [`store_handler_specs`],
//! because `mail/tools/store_handler` (the `@store_handler` machinery) is
//! ported by another unit: the registration and the dispatch
//! (`execute_for_user` → `getattr(controller, func_name)`) are left to the
//! integrator (see the status file).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::prelude::*;
use odoo_http::requestlib::Request;

use crate::tools::discuss::fields::{FieldFn, Fields, RelationParams};
use crate::tools::discuss::{AttrValue, StoreHandle};

use super::shared;
use super::_get_thread_with_access;

use shared::{domain, leaf};

// `SHARE_DOMAIN` (mail_message.py:33, unit mail-mdl-mail_message): the port
// cannot import another unit's module, so the constant is transcribed here —
// keep in sync with `models/mail_message.py`.
fn share_domain() -> Domain {
    Domain::condition("message_type", "!=", CondValue::from_value("tracking"))
        .and_(Domain::condition("is_internal", "=", CondValue::from_value(false)))
        .and_(Domain::condition("subtype_id.internal", "=", CondValue::from_value(false)))
}

/// `_get_supported_avatar_card_models(cls)` (webclient.py:207).
pub fn _get_supported_avatar_card_models() -> &'static [&'static str] {
    &["res.users", "res.partner"]
}

/// The `@store_handler` registrations of this controller, in the class-body
/// order: `(name, func_name, audience, readonly)` — the arguments of the
/// Python decorators (`store_handler(name, *, audience=..., readonly=...)`;
/// the Python defaults are `audience="internal"`, `readonly=True`).
pub fn store_handler_specs() -> Vec<(&'static str, &'static str, &'static str, bool)> {
    vec![
        ("mail.thread", "store_mail_thread", "everyone", true),
        ("init_messaging", "store_init_messaging", "everyone", true),
        ("res.partner", "store_get_res_partner", "everyone", true),
        ("res.users", "store_get_res_users", "everyone", true),
        ("mail.activity", "store_get_mail_activity", "internal", true),
        ("/mail/poll_option/votes", "store_poll_option_votes", "everyone", true),
        ("failures", "store_get_failures", "internal", true),
        ("/mail/thread/messages", "store_get_thread_messages", "everyone", false),
        ("systray_get_activities", "store_systray_get_activities", "internal", true),
        ("mail.canned.response", "store_mail_canned_response", "internal", true),
        ("avatar_card", "store_avatar_card", "internal", true),
    ]
}

/// `_process_request_loop(self, store, fetch_params)` (webclient.py:16).
pub async fn _process_request_loop(req: &Request, store: &StoreHandle, fetch_params: &Value) -> OdooResult<()> {
    let env = req.env()?;
    // aggregate of messages to return, to batch them in a single query when
    // all the fetch params have been processed
    req.update_context(vals! {
        "messages": shared::rec_ids_value(&env.model("mail.message"))?,
        "add_inbox_fields": false,
        "add_chatter_fields": false,
    })?;
    // `super()._process_request_loop(store, fetch_params)` — the dispatch of
    // `StoreController._process_request_loop` (controllers/store.py, unit
    // mail-ctl-attachment).
    store_controller_process_request_loop(req, store, fetch_params).await?;
    let messages_ids = shared::context_value(&env, "messages")?;
    if !messages_ids.is_truthy() {
        return Ok(());
    }
    let messages = env.model("mail.message").browse(shared::ids_of(&messages_ids));
    let add_inbox_fields = env.context().get("add_inbox_fields").map(Value::is_truthy).unwrap_or(false);
    let add_chatter_fields = env.context().get("add_chatter_fields").map(Value::is_truthy).unwrap_or(false);
    let mut fields_params = Object::new();
    if add_inbox_fields {
        fields_params.insert("inbox_fields".to_string(), Value::Bool(true));
    }
    if add_chatter_fields {
        fields_params.insert("chatter_fields".to_string(), Value::Bool(true));
    }
    if add_inbox_fields {
        // sudo: bus.bus: reading non-sensitive last id
        let bus_last_id = shared::ret_value(
            env.model("bus.bus").sudo(true).call("_bus_last_id", &[], &Object::new()).await?,
            "bus.bus._bus_last_id",
        )?;
        store
            .add(
                Some(&messages),
                Fields::Method("_store_message_fields".to_string()),
                false,
                Some(fields_params),
                false,
            )
            .await?;
        let by_model = shared::ret_object(
            messages.call("_records_by_model_name", &[], &Object::new()).await?,
            "mail.message._records_by_model_name",
        )?;
        for (model_name, ids) in &by_model {
            // `if not isinstance(records, request.env.registry["mail.thread"]): continue`
            if !shared::class_inherits_model(&env, model_name, "mail.thread") {
                continue;
            }
            let records = env.model(model_name).browse(shared::ids_of(ids));
            // sudo: mail.thread: users can read their own
            // message_needaction_counter on the thread
            let bus_last_id = bus_last_id.clone();
            store
                .add(
                    Some(&records),
                    Fields::Fn(FieldFn::new(move |res| {
                        let res = res.clone();
                        let bus_last_id = bus_last_id.clone();
                        Box::pin(async move {
                            res.attr("message_needaction_counter", AttrValue::NoValue, None, true, false).await?;
                            res.attr(
                                "message_needaction_counter_bus_id",
                                AttrValue::Static(bus_last_id),
                                None,
                                false,
                                false,
                            )
                            .await?;
                            Ok(())
                        })
                    })),
                    true,
                    None,
                    false,
                )
                .await?;
        }
    } else {
        store
            .add(
                Some(&messages),
                Fields::Method("_store_message_fields".to_string()),
                false,
                Some(fields_params),
                false,
            )
            .await?;
    }
    Ok(())
}

/// `StoreController._process_request_loop(store, fetch_params)`
/// (controllers/store.py:33, unit mail-ctl-attachment): the store handler
/// dispatch of the `/mail/store` route. The registry itself lives in
/// `mail/tools/store_handler` (unit mail-tls-store_handler).
async fn store_controller_process_request_loop(
    _req: &Request,
    _store: &StoreHandle,
    _fetch_params: &Value,
) -> OdooResult<()> {
    todo!(
        "TODO(port): webclient.py:20 uses mail.controllers.store.StoreController.\
         _process_request_loop (unit mail-ctl-attachment)"
    )
}

/// `store_mail_thread(self, store, thread_model, thread_id, request_list,
/// access_params=None, **kwargs)` (webclient.py:46).
pub async fn store_mail_thread(
    req: &Request,
    store: &StoreHandle,
    thread_model: &str,
    thread_id: &Value,
    request_list: Option<Value>,
    access_params: Option<&Object>,
) -> OdooResult<()> {
    let env = req.env()?;
    let thread = _get_thread_with_access(
        &env,
        thread_model,
        thread_id,
        "read",
        &access_params.cloned().unwrap_or_default(),
    )
    .await?;
    if thread.is_empty() {
        let thread = env.model(thread_model).browse(shared::py_int(thread_id)?);
        store
            .add(
                Some(&thread),
                Fields::Dict(vals! {"hasReadAccess": false, "hasWriteAccess": false}),
                true,
                None,
                false,
            )
            .await?;
    } else {
        let mut request_list = request_list;
        let is_internal = shared::ret_value(
            env.user().call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?
        .is_truthy();
        let has_read_access = thread
            .sudo(false)
            .with_context(vals! {"allowed_company_ids": v!([])})
            .has_access("read")
            .await?;
        if !is_internal || !has_read_access {
            // `request_list = []`
            request_list = Some(v!([]));
        }
        store
            .add(
                Some(&thread),
                Fields::Method("_store_thread_fields".to_string()),
                true,
                Some(vals! {"request_list": request_list.unwrap_or(Value::Null), "chatter_fields": true}),
                false,
            )
            .await?;
    }
    Ok(())
}

/// `store_init_messaging(self, store)` (webclient.py:67).
pub async fn store_init_messaging(req: &Request, _store: &StoreHandle) -> OdooResult<()> {
    let env = req.env()?;
    let member_domain = v!([v!(["is_self", "=", true]), v!(["rtc_inviting_session_id", "!=", false])]);
    let mut channels = env
        .model("discuss.channel")
        .search_fetch(&Value::from_vec([leaf("channel_member_ids", "any", member_domain)]), None, 0, None, None)
        .await?;
    let is_internal = shared::ret_value(
        env.user().call("_is_internal", &[], &Object::new()).await?,
        "res.users._is_internal",
    )?
    .is_truthy();
    if is_internal {
        // sudo: res.partner - reading the odoobot partner id is acceptable
        let odoobot = env
            .ref_("base.partner_root", true)
            .await?
            .ok_or_else(|| OdooError::internal("base.partner_root not found"))?
            .sudo(true);
        let odoobot_chat = env
            .model("discuss.channel")
            .search_fetch(
                &Value::from_vec([
                    v!(["channel_type", "=", "chat"]),
                    v!(["is_member", "=", true]),
                    leaf("channel_member_ids.partner_id", "=", odoobot.id()?.to_value()),
                ]),
                None,
                0,
                None,
                None,
            )
            .await?;
        channels = channels.union_one(&odoobot_chat)?;
    }
    // `request.update_context(channels=request.env.context["channels"] | channels)`
    let stored = env
        .model("discuss.channel")
        .browse(shared::ids_of(&shared::context_value(&env, "channels")?));
    let channels = stored.union_one(&channels)?;
    req.update_context(vals! {"channels": shared::rec_ids_value(&channels)?})?;
    Ok(())
}

/// `store_get_res_partner(self, store, id)` (webclient.py:85).
pub async fn store_get_res_partner(req: &Request, store: &StoreHandle, id: &Value) -> OdooResult<()> {
    let env = req.env()?;
    let partner = env
        .model("res.partner")
        .search_fetch(&domain([leaf("id", "=", id.clone())]), None, 0, None, None)
        .await?;
    store
        .add(Some(&partner), Fields::Method("_store_partner_fields".to_string()), false, None, false)
        .await?;
    Ok(())
}

/// `store_get_res_users(self, store, id)` (webclient.py:90).
pub async fn store_get_res_users(req: &Request, store: &StoreHandle, id: &Value) -> OdooResult<()> {
    let env = req.env()?;
    let user = env
        .model("res.users")
        .search_fetch(&domain([leaf("id", "=", id.clone())]), None, 0, None, None)
        .await?;
    store
        .add(Some(&user), Fields::Method("_store_user_fields".to_string()), false, None, false)
        .await?;
    Ok(())
}

/// `store_get_mail_activity(self, store, ids)` (webclient.py:95).
pub async fn store_get_mail_activity(req: &Request, store: &StoreHandle, ids: &Value) -> OdooResult<()> {
    let env = req.env()?;
    let activities = env
        .model("mail.activity")
        .with_context(vals! {"active_test": false})
        .search_fetch(&domain([leaf("id", "in", ids.clone())]), None, 0, None, None)
        .await?;
    store
        .add(Some(&activities), Fields::Method("_store_activity_fields".to_string()), false, None, false)
        .await?;
    Ok(())
}

/// `store_poll_option_votes(self, store, poll_option_id)` (webclient.py:102).
pub async fn store_poll_option_votes(req: &Request, store: &StoreHandle, poll_option_id: &Value) -> OdooResult<()> {
    let env = req.env()?;
    // sudo - mail.poll.option: validated by "_get_thread_with_access" afterwards.
    let opt_sudo = env
        .model("mail.poll.option")
        .sudo(true)
        .search(&domain([leaf("id", "=", poll_option_id.clone())]), 0, None, None)
        .await?;
    if opt_sudo.is_empty() {
        return Ok(());
    }
    let message = opt_sudo.recs("poll_id").await?.recs("start_message_id").await?;
    let model = message.get("model").await?.to_string();
    let res_id = message.get("res_id").await?;
    if _get_thread_with_access(&env, &model, &res_id, "read", &Object::new())
        .await?
        .is_empty()
    {
        return Ok(());
    }
    let vote_ids = opt_sudo.recs("vote_ids").await?;
    store
        .add(Some(&vote_ids), Fields::Method("_store_vote_fields".to_string()), false, None, false)
        .await?;
    Ok(())
}

/// `store_get_failures(self, store)` (webclient.py:110).
pub async fn store_get_failures(req: &Request, store: &StoreHandle) -> OdooResult<()> {
    let env = req.env()?;
    let partner_id = env.user().recs("partner_id").await?.id()?.to_value();
    let domain = Value::from_vec([
        leaf("author_id", "=", partner_id),
        v!(["notification_status", "in", v!(["bounce", "exception"])]),
        v!(["mail_message_id.message_type", "!=", "user_notification"]),
        v!(["mail_message_id.model", "!=", false]),
        v!(["mail_message_id.res_id", "!=", 0]),
    ]);
    // sudo as to not check ACL, which is far too costly
    // sudo: mail.notification - return only failures of current user as author
    let notifications = env
        .model("mail.notification")
        .sudo(true)
        .search(&domain, 0, Some(100), None)
        .await?;
    let messages = notifications.recs("mail_message_id").await?;
    // `found[message.model].append(message.res_id)`
    let mut found: HashMap<String, Vec<Value>> = HashMap::new();
    for message in messages.iter() {
        let model = message.get("model").await?.to_string();
        found.entry(model).or_default().push(message.get("res_id").await?);
    }
    // `existing = {model: set(request.env[model].browse(ids).exists().ids) for ...}`
    let mut existing: HashMap<String, Vec<Value>> = HashMap::new();
    for (model, ids) in &found {
        let id_value = Value::from_vec(ids.clone());
        let exists = env.model(model).browse(shared::ids_of(&id_value)).exists().await?;
        existing.insert(model.clone(), exists.ids().iter().map(Id::to_value).collect());
    }
    let valid = notifications
        .filtered(|n| {
            let existing = existing.clone();
            Box::pin(async move {
                let message = n.recs("mail_message_id").await?;
                let model = message.get("model").await?.to_string();
                let res_id = message.get("res_id").await?;
                Ok(existing
                    .get(&model)
                    .is_some_and(|ids| ids.iter().any(|id| id.py_eq(&res_id))))
            })
        })
        .await?;
    let lost = notifications.difference(&valid)?;
    // might break readonly status of mail/store, but in really rare cases
    // and solves it by removing useless notifications
    if !lost.is_empty() {
        // no unlink right except admin, ok to remove as lost anyway
        lost.sudo(true).call("unlink", &[], &Object::new()).await?;
    }
    let valid_messages = valid.recs("mail_message_id").await?;
    store
        .add(
            Some(&valid_messages),
            Fields::Method("_store_notification_fields".to_string()),
            false,
            None,
            false,
        )
        .await?;
    Ok(())
}

/// `store_get_thread_messages(self, store, thread_model, thread_id,
/// fetch_params=None, access_params=None)` (webclient.py:139).
pub async fn store_get_thread_messages(
    req: &Request,
    store: &StoreHandle,
    thread_model: &str,
    thread_id: &Value,
    fetch_params: Option<&Object>,
    access_params: Option<&Object>,
) -> OdooResult<()> {
    let env = req.env()?;
    req.update_context(vals! {"add_chatter_fields": true})?;
    let thread = _get_thread_with_access(
        &env,
        thread_model,
        thread_id,
        "read",
        &access_params.cloned().unwrap_or_default(),
    )
    .await?;
    if thread.is_empty() {
        return Ok(());
    }
    let mut domain = Domain::true_();
    let is_internal = shared::ret_value(
        env.user().call("_is_internal", &[], &Object::new()).await?,
        "res.users._is_internal",
    )?
    .is_truthy();
    let has_read_access = thread.sudo(false).has_access("read").await?;
    if !is_internal || !has_read_access {
        let message_types = shared::ret_value(
            thread.call("_get_customer_portal_message_types", &[], &Object::new()).await?,
            "mail.thread._get_customer_portal_message_types",
        )?;
        let empty_domain = shared::ret_value(
            env.model("mail.message").call("_get_empty_domain", &[], &Object::new()).await?,
            "mail.message._get_empty_domain",
        )?;
        domain = share_domain()
            .and_(Domain::condition("message_type", "in", CondValue::from_value(message_types)))
            .and_(Domain::new(&empty_domain)?.not());
    }
    let messages = _resolve_messages(
        req,
        store,
        Some(domain),
        Some(&thread),
        fetch_params,
        true,
        thread.env().su(),
    )
    .await?;
    let is_public = shared::ret_value(
        env.user().call("_is_public", &[], &Object::new()).await?,
        "res.users._is_public",
    )?
    .is_truthy();
    if !is_public {
        messages.call("set_message_done", &[], &Object::new()).await?;
    }
    Ok(())
}

/// `store_systray_get_activities(self, store)` (webclient.py:172).
pub async fn store_systray_get_activities(req: &Request, store: &StoreHandle) -> OdooResult<()> {
    let env = req.env()?;
    // sudo: bus.bus: reading non-sensitive last id
    let bus_last_id = shared::ret_value(
        env.model("bus.bus").sudo(true).call("_bus_last_id", &[], &Object::new()).await?,
        "bus.bus._bus_last_id",
    )?;
    let groups = shared::ret_value(
        env.model("res.users").call("_get_activity_groups", &[], &Object::new()).await?,
        "res.users._get_activity_groups",
    )?;
    // `activityCounter=sum(group.get("total_count", 0) for group in groups)`
    let mut activity_counter = 0i64;
    if let Some(items) = groups.as_slice() {
        for group in items {
            activity_counter += group.get("total_count").and_then(Value::as_i64).unwrap_or(0);
        }
    }
    let activities_to_assign_count = shared::ret_value(
        env.model("res.users")
            .call("_get_activities_to_assign_count", &[], &Object::new())
            .await?,
        "res.users._get_activities_to_assign_count",
    )?;
    store
        .add_global_values(
            None,
            vals! {
                "activities_to_assign_count": activities_to_assign_count,
                "activityCounter": activity_counter,
                "activity_counter_bus_id": bus_last_id,
                "activity_groups": groups,
            },
        )
        .await?;
    Ok(())
}

/// `store_mail_canned_response(self, store)` (webclient.py:184).
pub async fn store_mail_canned_response(req: &Request, store: &StoreHandle) -> OdooResult<()> {
    let env = req.env()?;
    let user_id = env.user().id()?.to_value();
    let group_ids = env
        .user()
        .recs("all_group_ids")
        .await?
        .ids()
        .iter()
        .map(Id::to_value)
        .collect::<Vec<_>>();
    let domain = Value::from_vec([
        v!(["|"]),
        leaf("create_uid", "=", user_id),
        leaf("group_ids", "in", Value::from_vec(group_ids)),
    ]);
    let responses = env
        .model("mail.canned.response")
        .search_fetch(&domain, None, 0, None, None)
        .await?;
    store
        .add(
            Some(&responses),
            Fields::Method("_store_canned_response_fields".to_string()),
            false,
            None,
            false,
        )
        .await?;
    Ok(())
}

/// `store_avatar_card(self, store, id=None, model=None)` (webclient.py:196).
pub async fn store_avatar_card(
    req: &Request,
    store: &StoreHandle,
    id: Option<&Value>,
    model: Option<&str>,
) -> OdooResult<()> {
    if !id.is_some_and(Value::is_truthy)
        || !model.is_some_and(|model| _get_supported_avatar_card_models().contains(&model))
    {
        return Ok(());
    }
    let env = req.env()?;
    let id = id.expect("checked above");
    let model = model.expect("checked above");
    let company_ids = shared::ret_value(
        env.user().call("_get_company_ids", &[], &Object::new()).await?,
        "res.users._get_company_ids",
    )?;
    let record = env
        .model(model)
        .with_context(vals! {"active_test": false, "allowed_company_ids": company_ids})
        .search(&domain([leaf("id", "=", id.clone())]), 0, None, None)
        .await?;
    store
        .add(Some(&record), Fields::Method("_store_avatar_card_fields".to_string()), false, None, false)
        .await?;
    Ok(())
}

/// `_resolve_messages(self, store, /, *, domain=None, thread=None,
/// fetch_params=None, add_to_store=True, sudo=False)` (webclient.py:211).
pub async fn _resolve_messages(
    req: &Request,
    store: &StoreHandle,
    domain: Option<Domain>,
    thread: Option<&odoo_orm::records::Records>,
    fetch_params: Option<&Object>,
    add_to_store: bool,
    sudo: bool,
) -> OdooResult<odoo_orm::records::Records> {
    let env = req.env()?;
    let mut kwargs = Object::new();
    if let Some(domain) = &domain {
        // the dynamic call carries the domain as its polish-notation list
        // (`Domain.__iter__`)
        kwargs.insert("domain".into(), Value::from_vec(domain.iter_legacy()));
    }
    if let Some(thread) = thread {
        kwargs.insert("thread".into(), shared::rec_ids_value(thread)?);
    }
    if let Some(fetch_params) = fetch_params {
        for (key, value) in fetch_params {
            kwargs.insert(key.clone(), value.clone());
        }
    }
    let mut fetch_res = shared::ret_object(
        env.model("mail.message")
            .sudo(sudo)
            .call("_message_fetch", &[], &kwargs)
            .await?,
        "mail.message._message_fetch",
    )?;
    // `messages = fetch_res.pop("messages")`
    let messages_ids = fetch_res
        .shift_remove("messages")
        .ok_or_else(|| OdooError::internal("mail.message._message_fetch returned no 'messages' key"))?;
    let messages = env.model("mail.message").browse(shared::ids_of(&messages_ids));
    if add_to_store {
        let stored = env
            .model("mail.message")
            .browse(shared::ids_of(&shared::context_value(&env, "messages")?));
        let messages_union = stored.union_one(&messages)?;
        req.update_context(vals! {"messages": shared::rec_ids_value(&messages_union)?})?;
    }
    // `store.resolve_data_request(lambda res: (
    //     [res.attr(k, v) for k, v in fetch_res.items()],
    //     res.many("messages", [], value=messages),
    // ))`
    let fetch_res = fetch_res.clone();
    let messages_for_fn = messages.clone();
    let fields = Fields::Fn(FieldFn::new(move |res| {
        let res = res.clone();
        let fetch_res = fetch_res.clone();
        let messages = messages_for_fn.clone();
        Box::pin(async move {
            let shared_parts = res.shared_handle()?;
            for (key, value) in &fetch_res {
                res.attr(key, AttrValue::Static(value.clone()), None, false, false).await?;
            }
            shared::many_with_value(
                &shared_parts,
                &res,
                "messages",
                &messages,
                Fields::List(Vec::new()),
                &RelationParams::default(),
            )
            .await?;
            Ok(())
        })
    }));
    store.resolve_data_request(Some(fields), None).await?;
    Ok(messages)
}
