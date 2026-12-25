//! Port of `odoo/addons/mail/controllers/discuss/public_page.py` (unit
//! mail-ctl-thread): `class PublicPageController` — the public chat / meet
//! pages, the invitation route and the public discuss template.
//!
//! `request.geoip` (requestlib.py:132: `GeoIP(httprequest.remote_addr or '')`)
//! is read through the shim's `geoip::GeoIP` on the request address; the
//! `time zone from the request` stays the `todo!` seam of
//! `mail.guest._get_timezone_from_request` (the same seam as
//! `tools/discuss/routes.rs`, unit mail-tls-discuss / the mail.guest port).

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use crate::tools::discuss::fields::{FieldFn, Fields, RelationParams, RelationTarget};
use crate::tools::discuss::{Store, StoreHandle};

use super::shared;

/// This module carries no store handler.
pub fn store_handler_specs() -> Vec<(&'static str, &'static str, &'static str, bool)> {
    Vec::new()
}

/// `discuss_channel_chat_from_token(self, create_token, channel_name=None,
/// fullscreen=None)` (public_page.py:23).
fn discuss_channel_chat_from_token_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let create_token = args.path.str("create_token")?.to_string();
        let channel_name = args.path.opt_str("channel_name")?.map(str::to_string);
        // `fullscreen` is used JS side by parsing the query string
        _response_discuss_channel_from_token(req, &create_token, channel_name.as_deref(), false).await
    })
}

/// The `@mail_route(["/chat/<string:create_token>",
/// "/chat/<string:create_token>/<string:channel_name>"], methods=["GET"],
/// type="http", auth="public")` routes.
fn discuss_channel_chat_from_token() -> Vec<Route> {
    shared::make_mail_route(
        &["/chat/<string:create_token>", "/chat/<string:create_token>/<string:channel_name>"],
        RoutingOpts::new()
            .set_option("methods", ["GET"])
            .set_option("type", "http")
            .set_option("auth", "public"),
        Some(&["fullscreen"]),
        "<function odoo.addons.mail.controllers.discuss.public_page.PublicPageController.\
         discuss_channel_chat_from_token>",
        shared::endpoint_of(discuss_channel_chat_from_token_endpoint),
    )
}

/// `discuss_channel_meet_from_token(self, create_token, channel_name=None,
/// fullscreen=None)` (public_page.py:35).
fn discuss_channel_meet_from_token_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let create_token = args.path.str("create_token")?.to_string();
        let channel_name = args.path.opt_str("channel_name")?.map(str::to_string);
        // `fullscreen` is used JS side by parsing the query string
        _response_discuss_channel_from_token(req, &create_token, channel_name.as_deref(), "video_full_screen")
            .await
    })
}

/// The `@mail_route(["/meet/<string:create_token>",
/// "/meet/<string:create_token>/<string:channel_name>"], methods=["GET"],
/// type="http", auth="public")` routes.
fn discuss_channel_meet_from_token() -> Vec<Route> {
    shared::make_mail_route(
        &["/meet/<string:create_token>", "/meet/<string:create_token>/<string:channel_name>"],
        RoutingOpts::new()
            .set_option("methods", ["GET"])
            .set_option("type", "http")
            .set_option("auth", "public"),
        Some(&["fullscreen"]),
        "<function odoo.addons.mail.controllers.discuss.public_page.PublicPageController.\
         discuss_channel_meet_from_token>",
        shared::endpoint_of(discuss_channel_meet_from_token_endpoint),
    )
}

/// `discuss_channel_invitation(self, channel_id, invitation_token,
/// email_token=None, fullscreen=None)` (public_page.py:41).
fn discuss_channel_invitation_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.path.int("channel_id")?;
        let invitation_token = args.path.str("invitation_token")?.to_string();
        let email_token = args.kwargs.opt_str("email_token")?.map(str::to_string);
        // `fullscreen` is used JS side by parsing the query string
        // `guest_email = email_token and verify_hash_signed(self.env(su=True),
        //  "mail.invite_email", email_token)`
        let mut guest_email_value = Value::Null;
        if let Some(email_token) = email_token.filter(|token| !token.is_empty()) {
            let su_env = env.derived(None, None, Some(true))?;
            let secret = shared::config_param_str(&su_env, "database.secret").await?;
            guest_email_value = match odoo_tools::misc::verify_hash_signed(
                "mail.invite_email",
                &email_token,
                secret.as_bytes(),
            )? {
                Some(values) => values,
                None => Value::Bool(false),
            };
        }
        // `guest_email = email_normalize(guest_email)`
        let guest_email = guest_email_value
            .as_str()
            .and_then(|email| odoo_tools::mail::email_normalize(email, false));
        let channel = env.model("discuss.channel").browse(channel_id).exists().await?;
        // sudo: discuss.channel - channel access is validated with invitation_token
        let uuid = if channel.is_empty() {
            Value::Bool(false)
        } else {
            channel.sudo(true).get("uuid").await?
        };
        let uuid_matches = uuid
            .as_str()
            .is_some_and(|uuid| odoo_tools::misc::consteq_str(uuid, &invitation_token));
        if channel.is_empty() || !uuid.is_truthy() || !uuid_matches {
            return Err(req.not_found(None));
        }
        let store = Store::new(None, None, None, None).await?;
        store.add_global_values(None, vals! {"isChannelTokenSecret": true}).await?;
        _response_discuss_channel_invitation(req, &store, &channel, guest_email.as_deref()).await
    })
}

/// The `@mail_route("/chat/<int:channel_id>/<string:invitation_token>",
/// methods=["GET"], type="http", auth="public")` route.
fn discuss_channel_invitation() -> Vec<Route> {
    shared::make_mail_route(
        &["/chat/<int:channel_id>/<string:invitation_token>"],
        RoutingOpts::new()
            .set_option("methods", ["GET"])
            .set_option("type", "http")
            .set_option("auth", "public"),
        Some(&["email_token", "fullscreen"]),
        "<function odoo.addons.mail.controllers.discuss.public_page.PublicPageController.\
         discuss_channel_invitation>",
        shared::endpoint_of(discuss_channel_invitation_endpoint),
    )
}

/// `discuss_channel(self, channel_id, *, debug=None,
/// highlight_message_id=None, fullscreen=None)` (public_page.py:54).
fn discuss_channel_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.path.int("channel_id")?;
        // `debug`, `highlight_message_id` and `fullscreen` are used JS side by
        // parsing the query string
        let channel = env
            .model("discuss.channel")
            .search(&shared::domain([shared::leaf("id", "=", channel_id)]), 0, None, None)
            .await?;
        if channel.is_empty() {
            return Err(req.not_found(None));
        }
        let store = Store::new(None, None, None, None).await?;
        _response_discuss_public_template(req, &store, Some(&channel)).await
    })
}

/// The `@mail_route("/discuss/channel/<int:channel_id>", methods=["GET"],
/// type="http", auth="public")` route.
fn discuss_channel() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss/channel/<int:channel_id>"],
        RoutingOpts::new()
            .set_option("methods", ["GET"])
            .set_option("type", "http")
            .set_option("auth", "public"),
        Some(&["debug", "highlight_message_id", "fullscreen"]),
        "<function odoo.addons.mail.controllers.discuss.public_page.PublicPageController.\
         discuss_channel>",
        shared::endpoint_of(discuss_channel_endpoint),
    )
}

/// `discuss_public(self, *, debug=None, active_id=None)` (public_page.py:62).
fn discuss_public_endpoint<'a>(
    req: &'a Request,
    _args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        // `debug` and `active_id` are client-side state of the public page
        let (_, guest) = shared::current_persona(&env).await?;
        let is_public = shared::ret_value(
            env.user().call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?
        .is_truthy();
        if is_public && guest.is_empty() {
            return Err(req.not_found(None));
        }
        let store = Store::new(None, None, None, None).await?;
        _response_discuss_public_template(req, &store, None).await
    })
}

/// The `@mail_route("/discuss", methods=["GET"], type="http", auth="public")`
/// route.
fn discuss_public() -> Vec<Route> {
    shared::make_mail_route(
        &["/discuss"],
        RoutingOpts::new()
            .set_option("methods", ["GET"])
            .set_option("type", "http")
            .set_option("auth", "public"),
        Some(&["debug", "active_id"]),
        "<function odoo.addons.mail.controllers.discuss.public_page.PublicPageController.\
         discuss_public>",
        shared::endpoint_of(discuss_public_endpoint),
    )
}

/// `_response_discuss_channel_from_token(self, create_token,
/// channel_name=None, default_display_mode=False)` (public_page.py:68).
async fn _response_discuss_channel_from_token(
    req: &Request,
    create_token: &str,
    channel_name: Option<&str>,
    default_display_mode: impl Into<Value>,
) -> OdooResult<Response> {
    let env = req.env()?;
    // sudo: ir.config_parameter - reading hard-coded key and using it in a
    // simple condition
    if !shared::config_param_bool(&env, "mail.chat_from_token").await? {
        return Err(req.not_found(None));
    }
    // sudo: discuss.channel - channel access is validated with invitation_token
    let channel_sudo = env
        .model("discuss.channel")
        .sudo(true)
        .search(&shared::domain([shared::leaf("uuid", "=", create_token)]), 0, None, None)
        .await?;
    let channel_sudo = if channel_sudo.is_empty() {
        let vals = vals! {
            "channel_type": "channel",
            "default_display_mode": default_display_mode.into(),
            "group_public_id": Value::Null,
            "name": channel_name.map(Value::from).unwrap_or(Value::from(create_token)),
            "uuid": create_token,
        };
        match channel_sudo.call("create", &[Value::Object(vals)], &Object::new()).await {
            Ok(ret) => shared::ret_records(ret, &env, "discuss.channel")?,
            Err(err) if err.to_string().contains("duplicate key value violates unique constraint") => {
                // psycopg2.errors.UniqueViolation: concurrent insert attempt:
                // another request created the channel. commit the current
                // transaction and get the channel.
                env.cr().commit().await?;
                env.model("discuss.channel")
                    .sudo(true)
                    .search(&shared::domain([shared::leaf("uuid", "=", create_token)]), 0, None, None)
                    .await?
            }
            Err(err) => return Err(err),
        }
    } else {
        channel_sudo
    };
    let store = Store::new(None, None, None, None).await?;
    store.add_global_values(None, vals! {"isChannelTokenSecret": false}).await?;
    _response_discuss_channel_invitation(req, &store, &channel_sudo.sudo(false), None).await
}

/// `_response_discuss_channel_invitation(self, store, channel,
/// guest_email=None)` (public_page.py:93).
async fn _response_discuss_channel_invitation(
    req: &Request,
    store: &StoreHandle,
    channel: &odoo_orm::records::Records,
    guest_email: Option<&str>,
) -> OdooResult<Response> {
    let env = req.env()?;
    // group restriction takes precedence over token
    // sudo - res.groups: can access group public id of parent channel to
    // determine if we can access the channel.
    let mut group_public_id = channel.recs("group_public_id").await?;
    if group_public_id.is_empty() {
        group_public_id = channel.recs("parent_channel_id").await?.sudo(true).recs("group_public_id").await?;
    }
    if !group_public_id.is_empty() {
        let all_group_ids = env.user().recs("all_group_ids").await?;
        let member = all_group_ids
            .ids()
            .iter()
            .any(|id| group_public_id.ids().contains(id));
        if !member {
            // `raise request.not_found()`
            return Err(req.not_found(None));
        }
    }
    let guest_from_context = shared::ret_records(
        env.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
        &env,
        "mail.guest",
    )?;
    let guest_already_known = !guest_from_context.is_empty();
    let mut channel = channel.clone();
    if guest_email.is_some() && !guest_already_known {
        // sudo: discuss.channel.member - searching pending members with sudo
        // to get access rights as guest won't have access to.
        let pending_member_sudo = env
            .model("discuss.channel.member")
            .sudo(true)
            .search_fetch(
                &shared::domain([
                    shared::leaf("channel_id", "=", channel.id()?.to_value()),
                    v!(["invitation_sent_dt", "!=", false]),
                    shared::leaf("guest_id.email", "=", guest_email.map(Value::from).unwrap_or(Value::Null)),
                ]),
                None,
                0,
                Some(1),
                None,
            )
            .await?;
        if !pending_member_sudo.is_empty() {
            let pending_guest_sudo = pending_member_sudo.recs("guest_id").await?;
            pending_guest_sudo.call("_set_auth_cookie", &[], &Object::new()).await?;
            let guest_from_context = pending_guest_sudo.sudo(false);
            channel = channel.with_context(vals! {"guest": shared::rec_ids_value(&guest_from_context)?});
        }
    }
    // `with replace_exceptions(UserError, by=NotFound()): ...` — the UserError
    // of the persona creation is re-raised as a NotFound
    // sudo: mail.guest - creating a guest and its member inside a channel of
    // which they have the token
    let guest = match persona_for_channel(req, &channel, guest_email).await {
        Ok((_, guest)) => guest,
        Err(err) if err.is_user_error() => return Err(req.not_found(None)),
        Err(err) => return Err(err),
    };
    if guest_email.is_some() && !guest.get("email").await?.is_truthy() {
        // sudo - mail.guest: writing email address of self guest is allowed
        guest.sudo(true).set("email", guest_email.map(Value::from).unwrap_or(Value::Null)).await?;
    }
    let mut channel = channel;
    if !guest.is_empty() && !guest_already_known {
        store.add_global_values(None, vals! {"is_welcome_page_displayed": true}).await?;
        channel = channel.with_context(vals! {"guest": shared::rec_ids_value(&guest)?});
    }
    let is_internal = shared::ret_value(
        env.user().call("_is_internal", &[], &Object::new()).await?,
        "res.users._is_internal",
    )?
    .is_truthy();
    if is_internal {
        return req
            .redirect(
                &format!("/odoo/action-mail.action_discuss?active_id={}", channel.id()?.to_value().to_string()),
                303,
                true,
            )
            .await;
    }
    _response_discuss_public_template(req, store, Some(&channel)).await
}

/// `channel.sudo()._find_or_create_persona_for_channel(guest_name=...,
/// country_code=request.geoip.country_code,
/// timezone=request.env["mail.guest"]._get_timezone_from_request(request))` —
/// the timezone read is the `_get_timezone_from_request` seam (the request
/// object cannot cross a dynamic call; see tools/discuss/routes.rs:68, unit
/// mail-tls-discuss / the mail.guest port). The ported shape once the seam
/// is filled:
///
/// ```ignore
/// let env = req.env()?;
/// let country_code = GeoIP::new(req.remote_addr().unwrap_or_default()).country_code();
/// let mut kwargs = Object::new();
/// kwargs.insert("guest_name".into(), guest_email.map(Value::from).unwrap_or(Value::from("")));
/// kwargs.insert("country_code".into(), country_code.map(Value::from).unwrap_or(Value::Null));
/// kwargs.insert("timezone".into(), timezone);
/// let persona = shared::ret_value(channel.sudo(true)
///     .call("_find_or_create_persona_for_channel", &[], &kwargs).await?, "..")?;
/// // → (res.users recordset, mail.guest recordset) browsed from the pair
/// ```
async fn persona_for_channel(
    req: &Request,
    channel: &odoo_orm::records::Records,
    guest_email: Option<&str>,
) -> OdooResult<(odoo_orm::records::Records, odoo_orm::records::Records)> {
    let _ = (req, channel, guest_email);
    todo!(
        "TODO(port): public_page.py:121 passes the Request to mail.guest.\
         _get_timezone_from_request (same seam as tools/discuss/routes.rs:68)"
    )
}

/// `_response_discuss_public_template(self, store, channel=None)`
/// (public_page.py:133).
async fn _response_discuss_public_template(
    req: &Request,
    store: &StoreHandle,
    channel: Option<&odoo_orm::records::Records>,
) -> OdooResult<Response> {
    let env = req.env()?;
    let company_name = env.company().await?.get("name").await?;
    store
        .add_global_values(None, vals! {"companyName": company_name, "inPublicPage": true})
        .await?;
    if let Some(channel) = channel {
        store
            .add(Some(channel), Fields::Method("_store_channel_fields".to_string()), false, None, false)
            .await?;
        // sudo: res.users - can access the avatar card of the creator of an
        // accessible channel
        let fields = Fields::Fn(FieldFn::new(|res| {
            let res = res.clone();
            Box::pin(async move {
                res.one(
                    RelationTarget::FieldName("create_uid".to_string()),
                    Fields::Method("_store_avatar_card_fields".to_string()),
                    RelationParams {
                        sudo: true,
                        ..RelationParams::default()
                    },
                )
                .await?;
                Ok(())
            })
        }));
        store.add(Some(channel), fields, false, None, false).await?;
        // `store.add_model_values("DiscussApp", lambda res: res.one("thread", [],
        //  as_thread=True, value=channel))`
        let channel = channel.clone();
        let fields = Fields::Fn(FieldFn::new(move |res| {
            let res = res.clone();
            let channel = channel.clone();
            Box::pin(async move {
                let shared_parts = res.shared_handle()?;
                shared::one_with_value(
                    &shared_parts,
                    &res,
                    "thread",
                    &channel,
                    Fields::List(Vec::new()),
                    &RelationParams {
                        as_thread: true,
                        ..RelationParams::default()
                    },
                )
                .await?;
                Ok(())
            })
        }));
        store.add_model_values("DiscussApp", fields, None, false).await?;
    }
    let session_info = shared::ret_object(
        env.model("ir.http").call("session_info", &[], &Object::new()).await?,
        "ir.http.session_info",
    )?;
    let mut qcontext = Object::new();
    qcontext.insert("session_info".into(), Value::Object(session_info));
    qcontext.insert("store_data".into(), shared::store_as_dict(store)?);
    // `request.render(template, qcontext, lazy=true)` — the lazy branch of
    // `Request::render`, inlined because the shim's `render` future is not
    // `Send` (see digest-ctl-portal: INTEGRATION: call `req.render(..)` once
    // it is `Send`).
    let mut response = Response::new(ResponseBody::Empty);
    response.set_default(Some("mail.discuss_public_channel_template"), Some(qcontext), None);
    Ok(response)
}

/// The routes of `discuss/public_page.py`, in the decorator order.
pub fn defs() -> Vec<Route> {
    let mut defs = Vec::new();
    defs.extend(discuss_channel_chat_from_token());
    defs.extend(discuss_channel_meet_from_token());
    defs.extend(discuss_channel_invitation());
    defs.extend(discuss_channel());
    defs.extend(discuss_public());
    defs
}
