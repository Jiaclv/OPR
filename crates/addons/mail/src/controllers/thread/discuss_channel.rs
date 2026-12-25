//! Port of `odoo/addons/mail/controllers/discuss/channel.py` (unit
//! mail-ctl-thread): `class DiscussChannelWebclientController(WebclientController)`
//! (override to add discuss channel specific features) and
//! `class ChannelController` (the channel routes).

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use crate::tools::discuss::fields::{FieldFn, Fields, RelationParams};
use crate::tools::discuss::{FieldItem, Store, StoreHandle};

use super::shared;
use super::webclient::{_process_request_loop as webclient_process_request_loop, _resolve_messages};

use shared::{domain, leaf};

// ---------------------------------------------------------------------------
// `class DiscussChannelWebclientController(WebclientController)`
// ---------------------------------------------------------------------------

/// The `@store_handler` registrations of this controller, in the class-body
/// order (`(name, func_name, audience, readonly)`; see webclient.rs).
pub fn store_handler_specs() -> Vec<(&'static str, &'static str, &'static str, bool)> {
    vec![
        ("has_hidden_channels", "store_has_hidden_channels", "everyone", true),
        ("discuss.channel", "store_add_discuss_channel_to_context", "everyone", true),
        ("/discuss/channel/members", "store_get_discuss_channel_members", "everyone", true),
        ("/discuss/channel/favorite", "store_set_discuss_channel_favorite", "everyone", false),
        ("/discuss/channel/meeting_to_group_chat", "store_convert_meeting_to_group_chat", "everyone", false),
        ("/discuss/channel/messages", "store_get_discuss_channel_messages", "everyone", false),
        ("/discuss/channel/pin", "store_set_discuss_channel_pin", "everyone", false),
        ("/discuss/get_or_create_chat", "store_get_or_create_chat", "everyone", false),
        ("/discuss/create_channel", "store_create_channel", "everyone", false),
        ("/discuss/channel/add_members", "store_discuss_channel_add_members", "everyone", false),
        ("/discuss/create_group", "store_create_group", "everyone", false),
    ]
}

/// `_process_request_loop(self, store, fetch_params)` (channel.py:18):
/// override to add discuss channel specific features.
pub async fn _process_request_loop(req: &Request, store: &StoreHandle, fetch_params: &Value) -> OdooResult<()> {
    let env = req.env()?;
    // aggregate of channels to return, to batch them in a single query when
    // all the fetch params have been processed
    req.update_context(vals! {
        "channels": shared::rec_ids_value(&env.model("discuss.channel"))?,
        "add_channels_last_message": false,
        "add_channels_last_needaction": false,
    })?;
    // `super()._process_request_loop(store, fetch_params)` — the web client's
    // loop of the parent controller (webclient.rs, this unit)
    webclient_process_request_loop(req, store, fetch_params).await?;
    let channels_ids = shared::context_value(&env, "channels")?;
    let channels = env.model("discuss.channel").browse(shared::ids_of(&channels_ids));
    if !channels.is_empty() {
        store
            .add(Some(&channels), Fields::Method("_store_channel_fields".to_string()), false, None, false)
            .await?;
        let self_member_id = channels.recs("self_member_id").await?;
        store
            .add(
                Some(&self_member_id),
                Fields::List(vec![FieldItem::Name("is_favorite".to_string())]),
                false,
                None,
                false,
            )
            .await?;
    }
    let add_channels_last_message =
        env.context().get("add_channels_last_message").map(Value::is_truthy).unwrap_or(false);
    if add_channels_last_message {
        // fetch channels data before messages to benefit from prefetching
        // (channel info might prefetch a lot of data that message format
        // could use)
        let last_messages = shared::ret_records(
            channels.call("_get_last_messages", &[], &Object::new()).await?,
            &env,
            "mail.message",
        )?;
        store
            .add(Some(&last_messages), Fields::Method("_store_message_fields".to_string()), false, None, false)
            .await?;
        store
            .add(Some(&channels), Fields::Dict(vals! {"last_message_fetched": true}), false, None, false)
            .await?;
    }
    let add_channels_last_needaction =
        env.context().get("add_channels_last_needaction").map(Value::is_truthy).unwrap_or(false);
    let channels_with_needaction = channels.filtered_field("message_needaction_counter").await?;
    if add_channels_last_needaction && !channels_with_needaction.is_empty() {
        let needaction_messages = shared::ret_records(
            channels_with_needaction
                .call("_get_last_needaction_messages", &[], &Object::new())
                .await?,
            &env,
            "mail.message",
        )?;
        store
            .add(
                Some(&needaction_messages),
                Fields::Method("_store_message_fields".to_string()),
                false,
                None,
                false,
            )
            .await?;
    }
    Ok(())
}

/// `store_has_hidden_channels(self, store)` (channel.py:43).
///
/// sudo: discuss.channel.member: sudo for performance. Checking existence of
/// hidden channels is acceptable, even if the channel is no longer accessible
/// to the user.
pub async fn store_has_hidden_channels(req: &Request, store: &StoreHandle) -> OdooResult<()> {
    let env = req.env()?;
    let has_hidden_channels = env
        .model("discuss.channel.member")
        .sudo(true)
        .search_count(
            &v!([
                v!(["is_self", "=", true]),
                v!(["is_pinned", "=", false]),
                v!(["channel_id.active", "=", true]),
            ]),
            Some(1),
        )
        .await?
        > 0;
    store.add_global_values(None, vals! {"has_hidden_channels": has_hidden_channels}).await?;
    Ok(())
}

/// `store_add_discuss_channel_to_context(self, store, ids=(),
/// with_last_message=False)` (channel.py:61).
pub async fn store_add_discuss_channel_to_context(
    req: &Request,
    _store: &StoreHandle,
    ids: Option<&Value>,
    with_last_message: bool,
) -> OdooResult<()> {
    let env = req.env()?;
    let channels = env
        .model("discuss.channel")
        .search(&domain([leaf("id", "in", ids.cloned().unwrap_or(Value::Null))]), 0, None, None)
        .await?;
    let stored = env
        .model("discuss.channel")
        .browse(shared::ids_of(&shared::context_value(&env, "channels")?));
    let channels = stored.union_one(&channels)?;
    req.update_context(vals! {"channels": shared::rec_ids_value(&channels)?})?;
    if with_last_message {
        req.update_context(vals! {"add_channels_last_message": true})?;
    }
    Ok(())
}

/// `store_get_discuss_channel_members(self, store, channel_id,
/// search_term=None, known_member_ids=None)` (channel.py:68).
pub async fn store_get_discuss_channel_members(
    req: &Request,
    store: &StoreHandle,
    channel_id: &Value,
    search_term: Option<&str>,
    known_member_ids: Option<&Value>,
) -> OdooResult<()> {
    let env = req.env()?;
    let channel = env
        .model("discuss.channel")
        .search(&domain([leaf("id", "=", channel_id.clone())]), 0, None, None)
        .await?;
    if channel.is_empty() {
        return Ok(());
    }
    let mut domain =
        Domain::condition("channel_id", "=", CondValue::from_value(channel.id()?.to_value()));
    if let Some(known_member_ids) = known_member_ids.filter(|ids| ids.is_truthy()) {
        domain = domain.and_(Domain::condition("id", "not in", CondValue::from_value(known_member_ids.clone())));
    }
    if let Some(search_term) = search_term.filter(|term| !term.is_empty()) {
        domain = domain.and_(
            Domain::condition("partner_id.name", "ilike", CondValue::from_value(search_term))
                .or_(Domain::condition("guest_id.name", "ilike", CondValue::from_value(search_term))),
        );
    }
    let domain = domain_to_value(&domain);
    let unknown_members = env
        .model("discuss.channel.member")
        .search_fetch(&domain, None, 0, Some(100), None)
        .await?;
    store
        .add(
            Some(&channel),
            Fields::List(vec![FieldItem::Name("member_count".to_string())]),
            false,
            None,
            false,
        )
        .await?;
    store
        .add(Some(&unknown_members), Fields::Method("_store_member_fields".to_string()), false, None, false)
        .await?;
    Ok(())
}

/// The polish-notation list of a domain — the `Value` the search calls carry
/// (`Domain.__iter__`).
fn domain_to_value(domain: &Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `store_set_discuss_channel_favorite(self, store, channel_id, is_favorite)`
/// (channel.py:93).
pub async fn store_set_discuss_channel_favorite(
    req: &Request,
    _store: &StoreHandle,
    channel_id: &Value,
    is_favorite: Value,
) -> OdooResult<()> {
    let env = req.env()?;
    let member = env
        .model("discuss.channel.member")
        .search(
            &domain([leaf("channel_id", "=", channel_id.clone()), v!(["is_self", "=", true])]),
            0,
            None,
            None,
        )
        .await?;
    if !member.is_empty() {
        member.set("is_favorite", is_favorite).await?;
    }
    Ok(())
}

/// `store_convert_meeting_to_group_chat(self, store, channel_id)`
/// (channel.py:102).
pub async fn store_convert_meeting_to_group_chat(req: &Request, _store: &StoreHandle, channel_id: &Value) -> OdooResult<()> {
    let env = req.env()?;
    let channel = env
        .model("discuss.channel")
        .search(&domain([leaf("id", "=", channel_id.clone())]), 0, None, None)
        .await?;
    if channel.is_empty() {
        return Ok(());
    }
    channel.set("default_display_mode", Value::Bool(false)).await?;
    // `Markup('<div ...>%s</div>') % self.env._("...") % {"user": ...}` — the
    // port has no Markup: the body crosses as its plain string (the
    // mail_thread_3 convention)
    let user_name = env.user().get("name").await?.to_string();
    let notification = format!(
        "<div class=\"o_mail_notification\" data-oe-type=\"meeting_to_group_chat\">{}</div>",
        format!("{} converted this meeting into a group chat", user_name),
    );
    channel
        .call(
            "message_post",
            &[],
            &vals! {"body": notification, "subtype_xmlid": "mail.mt_important_notification"},
        )
        .await?;
    Ok(())
}

/// `store_get_discuss_channel_messages(self, store, channel_id,
/// fetch_params=None)` (channel.py:111).
pub async fn store_get_discuss_channel_messages(
    req: &Request,
    store: &StoreHandle,
    channel_id: &Value,
    fetch_params: Option<&Object>,
) -> OdooResult<()> {
    let env = req.env()?;
    let channel = env
        .model("discuss.channel")
        .search(&domain([leaf("id", "=", channel_id.clone())]), 0, None, None)
        .await?;
    if channel.is_empty() {
        return Ok(());
    }
    let messages = _resolve_messages(req, store, None, Some(&channel), fetch_params, true, false).await?;
    messages.call("set_message_done", &[], &Object::new()).await?;
    // `if channel._get_last_messages() <= messages:` — a recordset subset
    // comparison (`__le__`)
    let last_messages = shared::ret_records(
        channel.call("_get_last_messages", &[], &Object::new()).await?,
        &env,
        "mail.message",
    )?;
    if recordset_is_subset(&last_messages, &messages) {
        store
            .add(Some(&channel), Fields::Dict(vals! {"last_message_fetched": true}), false, None, false)
            .await?;
    }
    Ok(())
}

/// Python `recordset_a <= recordset_b` (models.py:6274): the ids of `a` are a
/// subset of the ids of `b`.
pub(crate) fn recordset_is_subset(a: &odoo_orm::records::Records, b: &odoo_orm::records::Records) -> bool {
    a.ids().iter().all(|id| b.ids().contains(id))
}

/// `store_set_discuss_channel_pin(self, store, channel_id, pinned)`
/// (channel.py:124).
pub async fn store_set_discuss_channel_pin(
    req: &Request,
    store: &StoreHandle,
    channel_id: &Value,
    pinned: bool,
) -> OdooResult<()> {
    let env = req.env()?;
    let member = env
        .model("discuss.channel.member")
        .search_fetch(
            &domain([leaf("channel_id", "=", channel_id.clone()), v!(["is_self", "=", true])]),
            None,
            0,
            None,
            None,
        )
        .await?;
    if !member.is_empty() {
        // `member.unpin_dt = False if pinned else fields.Datetime.now()`
        let unpin_dt = if pinned {
            Value::Bool(false)
        } else {
            Value::Datetime(odoo_orm::fields_temporal::datetime_now())
        };
        member.set("unpin_dt", unpin_dt).await?;
    }
    store_has_hidden_channels(req, store).await?;
    Ok(())
}

/// `store_get_or_create_chat(self, store, partners_to)` (channel.py:132).
pub async fn store_get_or_create_chat(req: &Request, store: &StoreHandle, partners_to: &Value) -> OdooResult<()> {
    let env = req.env()?;
    let mut kwargs = Object::new();
    kwargs.insert("partners_to".into(), partners_to.clone());
    let resolve_channel = shared::ret_records(
        env.model("discuss.channel").call("_get_or_create_chat", &[], &kwargs).await?,
        &env,
        "discuss.channel",
    )?;
    if !resolve_channel.is_empty() {
        resolve_one_channel(store, &resolve_channel).await?;
        store_has_hidden_channels(req, store).await?;
    }
    Ok(())
}

/// `store.resolve_data_request(lambda res: res.one("channel",
/// "_store_channel_fields", value=resolve_channel))` — the resolve lambda of
/// the create / get-or-create handlers.
async fn resolve_one_channel(store: &StoreHandle, channel: &odoo_orm::records::Records) -> OdooResult<()> {
    let channel = channel.clone();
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
            .await?;
            Ok(())
        })
    }));
    store.resolve_data_request(Some(fields), None).await?;
    Ok(())
}

/// `store_create_channel(self, store, name, group_id, is_readonly)`
/// (channel.py:142).
pub async fn store_create_channel(
    req: &Request,
    store: &StoreHandle,
    name: &str,
    group_id: &Value,
    is_readonly: bool,
) -> OdooResult<()> {
    let env = req.env()?;
    let kwargs = vals! {"name": name, "group_id": group_id.clone(), "is_readonly": is_readonly};
    let resolve_channel = shared::ret_records(
        env.model("discuss.channel").call("_create_channel", &[], &kwargs).await?,
        &env,
        "discuss.channel",
    )?;
    if !resolve_channel.is_empty() {
        resolve_one_channel(store, &resolve_channel).await?;
    }
    Ok(())
}

/// `store_discuss_channel_add_members(self, store, channel_id, partner_ids=None,
/// user_ids=None, guest_ids=None, emails=None, invite_to_rtc_call=False,
/// post_joined_message=True)` (channel.py:153).
#[allow(clippy::too_many_arguments)]
pub async fn store_discuss_channel_add_members(
    req: &Request,
    _store: &StoreHandle,
    channel_id: &Value,
    partner_ids: Option<&Value>,
    user_ids: Option<&Value>,
    guest_ids: Option<&Value>,
    emails: Option<&Value>,
    invite_to_rtc_call: bool,
    post_joined_message: bool,
) -> OdooResult<()> {
    let env = req.env()?;
    let channel = env
        .model("discuss.channel")
        .search_fetch(&domain([leaf("id", "=", channel_id.clone())]), None, 0, None, None)
        .await?;
    if channel.is_empty() {
        return Ok(());
    }
    let users = env
        .model("res.users")
        .search_fetch(
            &domain([leaf("id", "in", user_ids.cloned().unwrap_or(Value::Null))]),
            Some(&["share", "email"]),
            0,
            None,
            None,
        )
        .await?;
    let partners = env
        .model("res.partner")
        .search_fetch(
            &domain([leaf("id", "in", partner_ids.cloned().unwrap_or(Value::Null))]),
            Some(&["partner_share", "email"]),
            0,
            None,
            None,
        )
        .await?;
    let guests;
    let is_internal = shared::ret_value(
        env.user().call("_is_internal", &[], &Object::new()).await?,
        "res.users._is_internal",
    )?
    .is_truthy();
    if is_internal {
        guests = env
            .model("mail.guest")
            .search_fetch(
                &domain([leaf("id", "in", guest_ids.cloned().unwrap_or(Value::Null))]),
                None,
                0,
                None,
                None,
            )
            .await?;
        // `if channel._allow_invite_by_email() and (all_emails := [...] )`
        let mut all_emails: Vec<Value> = match emails.filter(|emails| emails.is_truthy()) {
            Some(emails) => emails.as_slice().unwrap_or_default().to_vec(),
            None => Vec::new(),
        };
        let sharing_users = users.filtered_field("share").await?;
        all_emails.extend(sharing_users.mapped("email").await?);
        let sharing_partners = partners.filtered_field("partner_share").await?;
        all_emails.extend(sharing_partners.mapped("email").await?);
        let allow_invite = shared::ret_value(
            channel.call("_allow_invite_by_email", &[], &Object::new()).await?,
            "discuss.channel._allow_invite_by_email",
        )?
        .is_truthy();
        if allow_invite && all_emails.iter().any(Value::is_truthy) {
            let mut kwargs = Object::new();
            kwargs.insert("emails".into(), Value::from_vec(all_emails));
            channel.call("invite_by_email", &[], &kwargs).await?;
        }
    } else {
        // Non-internal users can only add themselves as guest.
        let (_, guest) = shared::current_persona(&env).await?;
        let guest_ids = guest_ids.filter(|ids| ids.is_truthy()).unwrap_or(&Value::Null).clone();
        let in_guest_ids = guest_ids
            .as_slice()
            .map(|ids| {
                let guest_id = guest.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false));
                ids.iter().any(|id| id.py_eq(&guest_id))
            })
            .unwrap_or(false);
        guests = if in_guest_ids { guest } else { env.model("mail.guest") };
    }
    let kwargs = vals! {
        "partners": shared::rec_ids_value(&partners)?,
        "users": shared::rec_ids_value(&users)?,
        "guests": shared::rec_ids_value(&guests)?,
        "invite_to_rtc_call": invite_to_rtc_call,
        "post_joined_message": post_joined_message,
    };
    channel.call("_add_members", &[], &kwargs).await?;
    Ok(())
}

/// `store_create_group(self, store, *, users_to, default_display_mode=False,
/// name="")` (channel.py:196).
pub async fn store_create_group(
    req: &Request,
    store: &StoreHandle,
    users_to: &Value,
    default_display_mode: bool,
    name: &str,
) -> OdooResult<()> {
    let env = req.env()?;
    let users = env
        .model("res.users")
        .with_context(vals! {"active_test": false})
        .search_fetch(&domain([leaf("id", "in", users_to.clone())]), None, 0, None, None)
        .await?;
    let kwargs = vals! {
        "users_to": shared::rec_ids_value(&users)?,
        "name": name,
        "default_display_mode": default_display_mode,
    };
    let resolve_channel = shared::ret_records(
        env.model("discuss.channel").call("_create_group", &[], &kwargs).await?,
        &env,
        "discuss.channel",
    )?;
    if !resolve_channel.is_empty() {
        resolve_one_channel(store, &resolve_channel).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `class ChannelController` (channel.py:214)
// ---------------------------------------------------------------------------

/// `discuss_channel_avatar_update(self, channel_id, data)` (channel.py:216).
fn discuss_channel_avatar_update_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.int("channel_id")?;
        let data = args.kwargs.req("data")?.clone();
        let channel = env
            .model("discuss.channel")
            .search(&domain([leaf("id", "=", channel_id)]), 0, None, None)
            .await?;
        if channel.is_empty() || !data.is_truthy() {
            return Err(req.not_found(None));
        }
        channel.call("write", &[vals! {"image_128": data}.into()], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/channel/update_avatar", methods=["POST"],
/// type="jsonrpc")` route.
fn discuss_channel_avatar_update() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/update_avatar"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc"),
        Some(&["channel_id", "data"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_channel_avatar_update>",
        shared::endpoint_of(discuss_channel_avatar_update_endpoint),
    )
}

/// `discuss_channel_mark_as_read(self, channel_id, last_message_id)`
/// (channel.py:223).
fn discuss_channel_mark_as_read_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.int("channel_id")?;
        let last_message_id = args.kwargs.req("last_message_id")?.clone();
        let member = env
            .model("discuss.channel.member")
            .search(
                &domain([leaf("channel_id", "=", channel_id), v!(["is_self", "=", true])]),
                0,
                None,
                None,
            )
            .await?;
        if member.is_empty() {
            // ignore if the member left in the meantime
            return Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?);
        }
        member.call("_mark_as_read", &[last_message_id], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/channel/mark_as_read", methods=["POST"],
/// type="jsonrpc", auth="public")` route.
fn discuss_channel_mark_as_read() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/mark_as_read"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["channel_id", "last_message_id"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_channel_mark_as_read>",
        shared::endpoint_of(discuss_channel_mark_as_read_endpoint),
    )
}

/// `discuss_channel_set_new_message_separator(self, channel_id, message_id)`
/// (channel.py:233).
fn discuss_channel_set_new_message_separator_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.int("channel_id")?;
        let message_id = args.kwargs.req("message_id")?.clone();
        let member = env
            .model("discuss.channel.member")
            .search(
                &domain([leaf("channel_id", "=", channel_id), v!(["is_self", "=", true])]),
                0,
                None,
                None,
            )
            .await?;
        if member.is_empty() {
            return Err(req.not_found(None));
        }
        let separator = shared::ret_value(
            member.call("_set_new_message_separator", &[message_id], &Object::new()).await?,
            "discuss.channel.member._set_new_message_separator",
        )?;
        Ok(req.make_json_response(&separator, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/channel/set_new_message_separator",
/// methods=["POST"], type="jsonrpc", auth="public")` route.
fn discuss_channel_set_new_message_separator() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/set_new_message_separator"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["channel_id", "message_id"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_channel_set_new_message_separator>",
        shared::endpoint_of(discuss_channel_set_new_message_separator_endpoint),
    )
}

/// `discuss_channel_notify_typing(self, channel_id, is_typing)`
/// (channel.py:243).
fn discuss_channel_notify_typing_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.int("channel_id")?;
        let is_typing = args.kwargs.req("is_typing")?.is_truthy();
        let channel = env
            .model("discuss.channel")
            .search(&domain([leaf("id", "=", channel_id)]), 0, None, None)
            .await?;
        if channel.is_empty() {
            // Ignore if the conversation was deleted in the meantime (e.g.
            // composer still notifies stop-typing after an empty chat was
            // unlinked on close).
            return Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?);
        }
        // Do not create member automatically when setting typing to `False`
        // as it could be resulting from the user leaving.
        if is_typing {
            channel.call("_find_or_create_member_for_self", &[], &Object::new()).await?;
        }
        let self_member_id = channel.recs("self_member_id").await?;
        self_member_id.call("_notify_typing", &[Value::Bool(is_typing)], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/channel/notify_typing", methods=["POST"],
/// type="jsonrpc", auth="public")` route.
fn discuss_channel_notify_typing() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/notify_typing"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["channel_id", "is_typing"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_channel_notify_typing>",
        shared::endpoint_of(discuss_channel_notify_typing_endpoint),
    )
}

/// `load_attachments(self, channel_id, limit=30, before=None)` (channel.py:256):
/// load attachments of a channel. If before is set, load attachments older
/// than the given id.
///
/// :param channel_id: id of the channel
/// :param limit: maximum number of attachments to return
/// :param before: id of the attachment from which to load older attachments
fn load_attachments_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.int("channel_id")?;
        // `limit=30`: the default of the handler signature
        let limit = args.kwargs.opt_int("limit")?.unwrap_or(30);
        let before = args.kwargs.opt("before")?.filter(Value::is_truthy);
        let channel = env
            .model("discuss.channel")
            .search(&domain([leaf("id", "=", channel_id)]), 0, None, None)
            .await?;
        if channel.is_empty() {
            return Err(req.not_found(None));
        }
        let mut domain = vec![
            leaf("res_id", "=", channel_id),
            v!(["res_model", "=", "discuss.channel"]),
        ];
        if let Some(before) = &before {
            domain.push(leaf("id", "<", before.clone()));
        }
        // sudo: ir.attachment - reading attachments of a channel that the
        // current user can access
        let attachments = env
            .model("ir.attachment")
            .sudo(true)
            .search(&Value::from_vec(domain), 0, Some(limit), Some("id DESC"))
            .await?;
        let store = Store::new(None, None, None, None).await?;
        store
            .add(Some(&attachments), Fields::Method("_store_attachment_fields".to_string()), false, None, false)
            .await?;
        Ok(req
            .make_json_response(
                &v!({"store_data": shared::store_as_dict(&store)?, "count": attachments.len()}),
                Default::default(),
                None,
                200,
            )
            .await?)
    })
}

/// The `@mail_route("/discuss/channel/attachments", methods=["POST"],
/// type="jsonrpc", auth="public", readonly=True)` route.
fn load_attachments() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/attachments"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public")
            .set_option("readonly", true),
        Some(&["channel_id", "limit", "before"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.load_attachments>",
        shared::endpoint_of(load_attachments_endpoint),
    )
}

/// `discuss_channel_sub_channel_create(self, parent_channel_id,
/// from_message_id=None, name=None)` (channel.py:278).
fn discuss_channel_sub_channel_create_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let parent_channel_id = args.kwargs.int("parent_channel_id")?;
        let from_message_id = args.kwargs.opt("from_message_id")?.filter(Value::is_truthy);
        let name = args.kwargs.opt_str("name")?.map(str::to_string);
        let channel = env
            .model("discuss.channel")
            .search(&domain([leaf("id", "=", parent_channel_id)]), 0, None, None)
            .await?;
        if channel.is_empty() {
            return Err(req.not_found(None));
        }
        let is_readonly = channel.get("is_readonly").await?.is_truthy();
        let can_self_edit = shared::ret_value(
            channel.call("can_self_editable_channel", &[], &Object::new()).await?,
            "discuss.channel.can_self_editable_channel",
        )?
        .is_truthy();
        if is_readonly && !can_self_edit {
            // `raise AccessError(self.env._("Only channel owners and admins
            //  can create threads in a read-only channel."))`
            return Err(OdooError::access(
                "Only channel owners and admins can create threads in a read-only channel.",
            ));
        }
        let args = Value::from_vec(vec![
            from_message_id.unwrap_or(Value::Null),
            name.map(Value::from).unwrap_or(Value::Null),
        ]);
        let sub_channel = shared::ret_records(
            channel.call("_create_sub_channel", &[args], &Object::new()).await?,
            &env,
            "discuss.channel",
        )?;
        let store = Store::new(None, None, None, None).await?;
        store
            .add(Some(&sub_channel), Fields::Method("_store_channel_fields".to_string()), false, None, false)
            .await?;
        Ok(req
            .make_json_response(
                &v!({
                    "store_data": shared::store_as_dict(&store)?,
                    "sub_channel": sub_channel.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false)),
                }),
                Default::default(),
                None,
                200,
            )
            .await?)
    })
}

/// The `@mail_route("/discuss/channel/sub_channel/create", methods=["POST"],
/// type="jsonrpc", auth="public")` route.
fn discuss_channel_sub_channel_create() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/sub_channel/create"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["parent_channel_id", "from_message_id", "name"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_channel_sub_channel_create>",
        shared::endpoint_of(discuss_channel_sub_channel_create_endpoint),
    )
}

/// `discuss_channel_sub_channel_fetch(self, parent_channel_id,
/// search_term=None, before=None, limit=30)` (channel.py:293).
fn discuss_channel_sub_channel_fetch_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let parent_channel_id = args.kwargs.int("parent_channel_id")?;
        let search_term = args.kwargs.opt_str("search_term")?.map(str::to_string);
        let before = args.kwargs.opt("before")?.filter(Value::is_truthy);
        // `limit=30`: the default of the handler signature
        let limit = args.kwargs.opt_int("limit")?.unwrap_or(30);
        let channel = env
            .model("discuss.channel")
            .search(&domain([leaf("id", "=", parent_channel_id)]), 0, None, None)
            .await?;
        if channel.is_empty() {
            return Err(req.not_found(None));
        }
        let mut domain = vec![leaf("parent_channel_id", "=", channel.id()?.to_value())];
        if let Some(before) = &before {
            domain.push(leaf("id", "<", before.clone()));
        }
        if let Some(search_term) = search_term.filter(|term| !term.is_empty()) {
            domain.push(leaf("name", "ilike", search_term));
        }
        let sub_channels = env
            .model("discuss.channel")
            .search(&Value::from_vec(domain), 0, Some(limit), Some("id desc"))
            .await?;
        let store = Store::new(None, None, None, None).await?;
        store
            .add(Some(&sub_channels), Fields::Method("_store_channel_fields".to_string()), false, None, false)
            .await?;
        let last_messages = shared::ret_records(
            sub_channels.call("_get_last_messages", &[], &Object::new()).await?,
            &env,
            "mail.message",
        )?;
        store
            .add(Some(&last_messages), Fields::Method("_store_message_fields".to_string()), false, None, false)
            .await?;
        if !sub_channels.is_empty() {
            let ids = sub_channels.int_ids()?;
            env.cr()
                .execute(
                    "\n    SELECT id\n      FROM (\n          SELECT id,\n                  \
                     ROW_NUMBER() OVER (PARTITION BY channel_id ORDER BY id) AS rn\n            \
                     FROM discuss_channel_member\n           WHERE channel_id IN %s\n      )\n     \
                     WHERE rn <= 4;\n        ",
                    &[Value::Tuple(ids.into_iter().map(Value::Int).collect::<Vec<_>>())],
                )
                .await?;
            let rows = env.cr().fetchall().await?;
            let member_ids: Vec<Id> = rows
                .iter()
                .filter_map(|row| row.first().and_then(Value::as_i64))
                .map(Id::Db)
                .collect();
            let members = env.model("discuss.channel.member").browse(member_ids);
            store
                .add(Some(&members), Fields::Method("_store_member_fields".to_string()), false, None, false)
                .await?;
        }
        Ok(req
            .make_json_response(
                &v!({
                    "store_data": shared::store_as_dict(&store)?,
                    "sub_channel_ids": Value::from_vec(sub_channels.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
                }),
                Default::default(),
                None,
                200,
            )
            .await?)
    })
}

/// The `@mail_route("/discuss/channel/sub_channel/fetch", methods=["POST"],
/// type="jsonrpc", auth="public")` route.
fn discuss_channel_sub_channel_fetch() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/sub_channel/fetch"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["parent_channel_id", "search_term", "before", "limit"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_channel_sub_channel_fetch>",
        shared::endpoint_of(discuss_channel_sub_channel_fetch_endpoint),
    )
}

/// `discuss_delete_sub_channel(self, sub_channel_id)` (channel.py:327).
fn discuss_delete_sub_channel_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let sub_channel_id = args.kwargs.int("sub_channel_id")?;
        let channel = env
            .model("discuss.channel")
            .search_fetch(&domain([leaf("id", "=", sub_channel_id)]), None, 0, None, None)
            .await?;
        let parent = channel.recs("parent_channel_id").await?;
        let creator = channel.recs("create_uid").await?;
        // `channel.create_uid != request.env.user` — the recordset inequality
        // (`__ne__`, same model + same ids)
        let creator_is_user = creator.model_name() == env.user().model_name()
            && creator.ids() == env.user().ids();
        if channel.is_empty() || parent.is_empty() || !creator_is_user {
            return Err(req.not_found(None));
        }
        // `Markup('<div class="o_mail_notification" data-oe-type="thread_deletion">%s</div>')
        //  % channel.name` — the body crosses as a plain string
        let name = channel.get("name").await?.to_string();
        let body = format!(
            "<div class=\"o_mail_notification\" data-oe-type=\"thread_deletion\">{}</div>",
            name
        );
        parent
            .call(
                "message_post",
                &[],
                &vals! {"body": body, "subtype_xmlid": "mail.mt_comment"},
            )
            .await?;
        // sudo: discuss.channel - skipping ACL for users who created the thread
        channel.sudo(true).call("unlink", &[], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/channel/sub_channel/delete", methods=["POST"],
/// type="jsonrpc", auth="user")` route.
fn discuss_delete_sub_channel() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/sub_channel/delete"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["sub_channel_id"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_delete_sub_channel>",
        shared::endpoint_of(discuss_delete_sub_channel_endpoint),
    )
}

/// `discuss_channel_remove_member(self, member_id)` (channel.py:337).
fn discuss_channel_remove_member_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let member_id = args.kwargs.int("member_id")?;
        let channel_member = env
            .model("discuss.channel.member")
            .search(&domain([leaf("id", "=", member_id)]), 0, None, None)
            .await?;
        if channel_member.is_empty() {
            return Err(req.not_found(None));
        }
        channel_member.call("unlink", &[], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/channel/remove_member", methods=["POST"],
/// type="jsonrpc", auth="public")` route.
fn discuss_channel_remove_member() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/remove_member"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["member_id"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_channel_remove_member>",
        shared::endpoint_of(discuss_channel_remove_member_endpoint),
    )
}

/// `discuss_channel_member_resend_invitation(self, member_id)` (channel.py:344).
fn discuss_channel_member_resend_invitation_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let member_id = args.kwargs.int("member_id")?;
        let channel_member = env
            .model("discuss.channel.member")
            .search(&domain([leaf("id", "=", member_id)]), 0, None, None)
            .await?;
        let invitation_sent_dt = if channel_member.is_empty() {
            Value::Bool(false)
        } else {
            channel_member.get("invitation_sent_dt").await?
        };
        if channel_member.is_empty() || !invitation_sent_dt.is_truthy() {
            return Err(req.not_found(None));
        }
        let channel = channel_member.recs("channel_id").await?;
        let self_member_id = channel.recs("self_member_id").await?;
        if self_member_id.is_empty() {
            return Err(OdooError::access("Only members can send the invitation link again."));
        }
        let guest_email = channel_member.recs("guest_id").await?.get("email").await?;
        let partner_email = channel_member.recs("partner_id").await?.get("email").await?;
        let email = if guest_email.is_truthy() { guest_email } else { partner_email };
        channel.call("invite_by_email", &[Value::from_vec(vec![email])], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/channel/member/resend_invitation",
/// methods=["POST"], type="jsonrpc", auth="user")` route.
fn discuss_channel_member_resend_invitation() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/member/resend_invitation"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["member_id"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_channel_member_resend_invitation>",
        shared::endpoint_of(discuss_channel_member_resend_invitation_endpoint),
    )
}

/// `discuss_channel_set_channel_member_role(self, member_id, channel_role)`
/// (channel.py:354).
fn discuss_channel_set_channel_member_role_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let member_id = args.kwargs.int("member_id")?;
        let channel_role = args.kwargs.req("channel_role")?.clone();
        let channel_member = env
            .model("discuss.channel.member")
            .search(&domain([leaf("id", "=", member_id)]), 0, None, None)
            .await?;
        if channel_member.is_empty() {
            return Err(req.not_found(None));
        }
        let channel = channel_member.recs("channel_id").await?;
        // sudo: discuss.channel.member - reading channel role of is considered allowed
        let self_channel_role = channel.recs("self_member_id").await?.sudo(true).get("channel_role").await?;
        let has_system_group = shared::ret_value(
            env.user().call("has_group", &[v!("base.group_system")], &Object::new()).await?,
            "res.users.has_group",
        )?
        .is_truthy();
        if self_channel_role.as_str() != Some("owner") && !has_system_group {
            return Err(OdooError::access(
                "Only the channel owner or DB admins can modify member roles.",
            ));
        }
        let member_role = channel_member.sudo(true).get("channel_role").await?;
        let member_is_self = {
            let self_member = channel.recs("self_member_id").await?;
            channel_member.sudo(true).model_name() == self_member.model_name()
                && channel_member.sudo(true).ids() == self_member.ids()
        };
        if member_role.as_str() == Some("owner") && !member_is_self && !has_system_group {
            return Err(OdooError::access(
                "Removing ownership from an owner is not allowed. Please contact your DB administrator.",
            ));
        }
        // sudo: discuss.channel.member - writing channel role of a member is considered allowed
        channel_member.sudo(true).set("channel_role", channel_role).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/channel/member/set_role", methods=["POST"],
/// type="jsonrpc", auth="public")` route.
fn discuss_channel_set_channel_member_role() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/member/set_role"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["member_id", "channel_role"]),
        "<function odoo.addons.mail.controllers.discuss.channel.ChannelController.\
         discuss_channel_set_channel_member_role>",
        shared::endpoint_of(discuss_channel_set_channel_member_role_endpoint),
    )
}

/// The routes of `discuss/channel.py`, in the class / decorator order.
pub fn defs() -> Vec<Route> {
    let mut defs = Vec::new();
    defs.extend(discuss_channel_avatar_update());
    defs.extend(discuss_channel_mark_as_read());
    defs.extend(discuss_channel_set_new_message_separator());
    defs.extend(discuss_channel_notify_typing());
    defs.extend(load_attachments());
    defs.extend(discuss_channel_sub_channel_create());
    defs.extend(discuss_channel_sub_channel_fetch());
    defs.extend(discuss_delete_sub_channel());
    defs.extend(discuss_channel_remove_member());
    defs.extend(discuss_channel_member_resend_invitation());
    defs.extend(discuss_channel_set_channel_member_role());
    defs
}
