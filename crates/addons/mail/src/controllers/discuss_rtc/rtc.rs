//! Port of `odoo/addons/mail/controllers/discuss/rtc.py` (unit
//! mail-ctl-discuss_rtc): the module-level `_check_jwt` helper and
//! `class RtcController(Controller)` with its ten routes.
//!
//! Per docs/HTTP_DESIGN.md §3 every `@route` method becomes a handler
//! function plus a `Route` entry; the model calls go through
//! `req.env()?.model(...)` dynamically and the `Store` is the ported
//! `tools/discuss` one. The `@mail_route` routes — and `session_call_notify`,
//! whose `@route(...) @add_guest_to_context` stack is the same thing — go
//! through [`shared::make_mail_route`]; the plain `@route`s use
//! [`shared::make_route`].
//!
//! `_logger` (rtc.py:22) is declared but never used by the Python file; the
//! `log::` target of this module would be
//! `odoo.addons.mail.controllers.discuss.rtc`.

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::identifiers::Id;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};
use odoo_http::stream::STATIC_CACHE;
use odoo_tools::misc::file_open;

use super::shared::{
    bad_request, browse_scalar, endpoint_of, make_mail_route, make_route, new_store, py_int,
    recs_eq, ret_to_recs, ret_value, store_as_dict,
};
use crate::tools::discuss::fields::Fields;
use crate::tools::discuss::routes::get_derived_sfu_key;
use crate::tools::discuss::Store;

// ---------------------------------------------------------------------------
// `_check_jwt` (rtc.py:25)
// ---------------------------------------------------------------------------

/// `verify(jwt, channel_key, algorithm=Algorithm.HS256)` — the seam for the
/// `tools.jwt` port (`odoo.addons.mail.tools.jwt`), which is not compiled
/// into this unit crate. The integrator replaces the body with
/// `crate::tools::jwt::verify(jwt, key, jwt::Algorithm::Hs256)`.
fn jwt_verify_hs256(_jwt: &str, _key: &str) -> OdooResult<Object> {
    todo!("TODO(port): rtc.py:44 uses tools.jwt.verify with Algorithm.HS256 (unit mail-tls-web_push)")
}

/// The set-chain check `{"exp", "iat"} <= set(claims) <= {"exp", "iat",
/// "user_id"}` (rtc.py:47): the recording callbacks require the expiration
/// and issue-time claims and allow nothing but the optional `user_id`.
fn has_recording_claims(claims: &Object) -> bool {
    let required = ["exp", "iat"];
    let allowed = ["exp", "iat", "user_id"];
    required.iter().all(|key| claims.get(*key).is_some())
        && claims.keys().all(|key| allowed.contains(&key.as_str()))
}

/// The `user_id` claim check (rtc.py:49-53): `"user_id" in claims and
/// (isinstance(user_id, bool) or not isinstance(user_id, int) or
/// user_id <= 0)` rejects the claim — a browser-session claim is never a
/// recording one. `True` when there is no `user_id` claim at all.
fn recording_user_id_is_valid(claims: &Object) -> bool {
    match claims.get("user_id") {
        // the port keeps `Value::Bool` and `Value::Int` apart (`True` is not
        // an int here), so the bool rejection is the non-Int arm
        Some(Value::Int(user_id)) => *user_id > 0,
        Some(_) => false,
        None => true,
    }
}

/// `_check_jwt(request, channel)` (rtc.py:25): return authenticated SFU
/// recording claims or raise NotFound.
///
/// Recording callbacks require expiration and issue-time claims and reject
/// browser-session claims even when signed with the same channel key.
pub async fn _check_jwt(req: &Request, channel: &Records) -> OdooResult<Object> {
    if channel.is_empty() {
        // raise NotFound()
        return Err(req.not_found(None));
    }
    // `request.httprequest.headers.get("Authorization")`
    let Some(auth_header) = req.header("Authorization") else {
        return Err(req.not_found(None));
    };
    // `jwt = auth_header.split(" ")[1]` — an IndexError is a NotFound
    let jwt = match auth_header.split(' ').nth(1) {
        Some(jwt) => jwt,
        None => return Err(req.not_found(None)),
    };
    if jwt.is_empty() {
        return Err(req.not_found(None));
    }
    let env = req.env()?;
    // `channel_key = get_derived_sfu_key(request.env, channel.id)` — the id
    // goes into the HMAC message, it crosses as the plain int
    let channel_id = channel
        .id()?
        .as_i64()
        .ok_or_else(|| OdooError::internal("the channel of the recording callback is not saved"))?;
    let channel_key = get_derived_sfu_key(&env, &Value::Int(channel_id)).await?;
    // `claims = verify(jwt, channel_key, algorithm=Algorithm.HS256)` — a
    // `ValueError` is a NotFound
    let claims = match jwt_verify_hs256(jwt, &channel_key) {
        Ok(claims) => claims,
        Err(_) => return Err(req.not_found(None)),
    };
    if !has_recording_claims(&claims) {
        return Err(req.not_found(None));
    }
    if !recording_user_id_is_valid(&claims) {
        return Err(req.not_found(None));
    }
    Ok(claims)
}

// ---------------------------------------------------------------------------
// `class RtcController(Controller)` (rtc.py:57) — the port keeps its methods
// as free functions: one endpoint handler plus one route builder per method.
// ---------------------------------------------------------------------------

/// One unpacked item of `peer_notifications`
/// (`for sender_session_id, target_session_ids, content in
/// peer_notifications`).
type PeerNotification = (Value, Value, Value);

/// The unpacking of `peer_notifications` (rtc.py:71): every item must be a
/// triple, anything else is the Python unpacking `ValueError`.
fn parse_peer_notifications(value: &Value) -> OdooResult<Vec<PeerNotification>> {
    let Some(items) = value.as_slice() else {
        return Err(OdooError::internal(format!(
            "cannot unpack non-iterable {} object",
            value.type_name()
        )));
    };
    let mut parsed = Vec::with_capacity(items.len());
    for item in items {
        let Some(parts) = item.as_slice() else {
            return Err(OdooError::internal(format!(
                "cannot unpack non-iterable {} object",
                item.type_name()
            )));
        };
        if parts.len() != 3 {
            return Err(OdooError::internal(format!(
                "unpacking expects 3 items, got {}",
                parts.len()
            )));
        }
        parsed.push((parts[0].clone(), parts[1].clone(), parts[2].clone()));
    }
    Ok(parsed)
}

/// The `if (not session_sudo or (session_sudo.guest_id and
/// session_sudo.guest_id != guest) or (session_sudo.partner_id and
/// session_sudo.partner_id != request.env.user.partner_id)): continue`
/// filter (rtc.py:74-79) — whether the notification is dropped.
fn drop_notification(
    session_sudo: &Records,
    session_guest: &Records,
    session_partner: &Records,
    guest: &Records,
    user_partner: &Records,
) -> bool {
    session_sudo.is_empty()
        || (!session_guest.is_empty() && !recs_eq(session_guest, guest))
        || (!session_partner.is_empty() && !recs_eq(session_partner, user_partner))
}

/// `session_call_notify(self, peer_notifications)` (rtc.py:60, `@route
/// ("/mail/rtc/session/notify_call_members", methods=["POST"], type="jsonrpc",
/// auth="public")` over `@add_guest_to_context`). Sends content to other
/// session of the same channel, only works if the user is the user of that
/// session. This is used to send peer to peer information between sessions.
///
/// :param peer_notifications: list of tuple with the following elements:
///     - int sender_session_id: id of the session from which the content is sent
///     - list target_session_ids: list of the ids of the sessions that should receive the content
///     - string content: the content to send to the other sessions
fn session_call_notify_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let peer_notifications = parse_peer_notifications(args.kwargs.req("peer_notifications")?)?;
        // `guest = request.env["mail.guest"]._get_guest_from_context()`
        let guest = ret_to_recs(
            env.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
            &env,
            "mail.guest",
        )?;
        let user_partner = env.user().recs("partner_id").await?;
        // `notifications_by_session = defaultdict(list)` — keyed by the
        // session record, insertion ordered like the Python dict
        let mut notifications_by_session: Vec<(Records, Vec<(Vec<i64>, Value)>)> = Vec::new();
        for (sender_session_id, target_session_ids, content) in peer_notifications {
            // sudo: discuss.channel.rtc.session - only keeping sessions matching the current user
            let session_sudo =
                browse_scalar(&env, "discuss.channel.rtc.session", py_int(&sender_session_id)?)
                    .sudo(true)
                    .exists()
                    .await?;
            let session_guest = session_sudo.recs("guest_id").await?;
            let session_partner = session_sudo.recs("partner_id").await?;
            if drop_notification(&session_sudo, &session_guest, &session_partner, &guest, &user_partner) {
                continue;
            }
            // `[int(sid) for sid in target_session_ids]`
            let mut target_ids = Vec::new();
            for sid in target_session_ids.as_slice().unwrap_or_default() {
                target_ids.push(py_int(sid)?);
            }
            let existing = notifications_by_session
                .iter_mut()
                .find(|(session, _)| recs_eq(session, &session_sudo));
            match existing {
                Some((_, notifications)) => notifications.push((target_ids, content)),
                None => notifications_by_session.push((session_sudo, vec![(target_ids, content)])),
            }
        }
        for (session_sudo, notifications) in &notifications_by_session {
            // `session_sudo._notify_peers(notifications)`
            let pairs: Vec<Value> = notifications
                .iter()
                .map(|(ids, content)| {
                    let ids =
                        Value::from_vec(ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>());
                    Value::Tuple(vec![ids, content.clone()])
                })
                .collect();
            session_sudo.call("_notify_peers", &[Value::from_vec(pairs)], &Object::new()).await?;
        }
        // the method returns None: the JSON-RPC result is null
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@route("/mail/rtc/session/notify_call_members", methods=["POST"],
/// type="jsonrpc", auth="public")` over `@add_guest_to_context` route of
/// `session_call_notify` — the same stack as `@mail_route`.
fn session_call_notify() -> Vec<Route> {
    make_mail_route(
        &["/mail/rtc/session/notify_call_members"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["peer_notifications"]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.session_call_notify>",
        endpoint_of(session_call_notify_endpoint),
    )
}

/// `session_update_and_broadcast(self, session_id, values)` (rtc.py:85,
/// `@mail_route("/mail/rtc/session/update_and_broadcast", methods=["POST"],
/// type="jsonrpc", auth="public")`). Update a RTC session and broadcasts the
/// changes to the members of its channel, only works of the user is the user
/// of that session.
///
/// :param int session_id: id of the session to update
/// :param dict values: write dict for the fields to update
fn session_update_and_broadcast_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let session_id = args.kwargs.req("session_id")?.clone();
        let values = Value::Object(args.kwargs.object("values")?.clone());
        // `if request.env.user._is_public():`
        let is_public = ret_value(
            env.user().call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?
        .is_truthy();
        if is_public {
            let guest = ret_to_recs(
                env.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
                &env,
                "mail.guest",
            )?;
            if !guest.is_empty() {
                // sudo: discuss.channel.rtc.session - only keeping sessions matching the current user
                let session =
                    browse_scalar(guest.env(), "discuss.channel.rtc.session", py_int(&session_id)?)
                        .sudo(true)
                        .exists()
                        .await?;
                let session_guest = session.recs("guest_id").await?;
                if !session.is_empty() && recs_eq(&session_guest, &guest) {
                    session.call("_update_and_broadcast", &[values], &Object::new()).await?;
                }
            }
            return Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?);
        }
        // sudo: discuss.channel.rtc.session - only keeping sessions matching the current user
        let session = browse_scalar(&env, "discuss.channel.rtc.session", py_int(&session_id)?)
            .sudo(true)
            .exists()
            .await?;
        let session_partner = session.recs("partner_id").await?;
        let user_partner = env.user().recs("partner_id").await?;
        if !session.is_empty() && recs_eq(&session_partner, &user_partner) {
            session.call("_update_and_broadcast", &[values], &Object::new()).await?;
        }
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/rtc/session/update_and_broadcast", methods=["POST"],
/// type="jsonrpc", auth="public")` route of `session_update_and_broadcast`.
fn session_update_and_broadcast() -> Vec<Route> {
    make_mail_route(
        &["/mail/rtc/session/update_and_broadcast"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["session_id", "values"]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.session_update_and_broadcast>",
        endpoint_of(session_update_and_broadcast_endpoint),
    )
}

/// `channel_call_join(self, channel_id, check_rtc_session_ids=None,
/// camera=False)` (rtc.py:106, `@mail_route("/mail/rtc/channel/join_call",
/// methods=["POST"], type="jsonrpc", auth="public")`). Joins the RTC call of
/// a channel if the user is a member of that channel.
///
/// :param int channel_id: id of the channel to join
fn channel_call_join_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.req("channel_id")?.clone();
        let check_rtc_session_ids =
            args.kwargs.get("check_rtc_session_ids").cloned().unwrap_or(Value::Null);
        let camera = args.kwargs.get("camera").cloned().unwrap_or(Value::Bool(false));
        // `channel = request.env["discuss.channel"].search_fetch([("id", "=", channel_id)])`
        let channel = env
            .model("discuss.channel")
            .search_fetch(&v!([v!(["id", "=", channel_id])]), None, 0, None, None)
            .await?;
        if channel.is_empty() {
            return Err(req.not_found(None));
        }
        if channel.get("is_readonly").await?.is_truthy() {
            // `raise UserError(self.env._("Cannot join a call in a read-only channel."))`
            return Err(OdooError::user("Cannot join a call in a read-only channel."));
        }
        // `member = channel._find_or_create_member_for_self()`
        let member = ret_to_recs(
            channel.call("_find_or_create_member_for_self", &[], &Object::new()).await?,
            &env,
            "discuss.channel.member",
        )?;
        if member.is_empty() {
            // raise NotFound()
            return Err(req.not_found(None));
        }
        // `store = Store()` … `return store`
        let store = new_store().await?;
        // sudo: discuss.channel.rtc.session - member of current user can join call
        let mut kwargs = Object::new();
        kwargs.insert("check_rtc_session_ids".into(), check_rtc_session_ids);
        kwargs.insert("camera".into(), camera);
        member.sudo(true).call("_rtc_join_call", &[Store::to_value(&store)], &kwargs).await?;
        Ok(req.make_json_response(&store_as_dict(&store)?, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/rtc/channel/join_call", methods=["POST"],
/// type="jsonrpc", auth="public")` route of `channel_call_join`.
fn channel_call_join() -> Vec<Route> {
    make_mail_route(
        &["/mail/rtc/channel/join_call"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["channel_id", "check_rtc_session_ids", "camera"]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.channel_call_join>",
        endpoint_of(channel_call_join_endpoint),
    )
}

/// `channel_call_leave(self, channel_id, session_id=None)` (rtc.py:124,
/// `@mail_route("/mail/rtc/channel/leave_call", methods=["POST"],
/// type="jsonrpc", auth="public")`). Disconnects the current user from a rtc
/// call and clears any invitation sent to that user on this channel.
///
/// :param int channel_id: id of the channel from which to disconnect
/// :param int session_id: id of the leaving session
fn channel_call_leave_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.req("channel_id")?.clone();
        let session_id = args.kwargs.get("session_id").cloned().unwrap_or(Value::Null);
        let member = env
            .model("discuss.channel.member")
            .search(
                &v!([v!(["channel_id", "=", channel_id]), v!(["is_self", "=", true])]),
                0,
                None,
                None,
            )
            .await?;
        if member.is_empty() {
            // raise NotFound()
            return Err(req.not_found(None));
        }
        // sudo: discuss.channel.rtc.session - member of current user can leave call
        member.sudo(true).call("_rtc_leave_call", &[session_id], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/rtc/channel/leave_call", methods=["POST"],
/// type="jsonrpc", auth="public")` route of `channel_call_leave`.
fn channel_call_leave() -> Vec<Route> {
    make_mail_route(
        &["/mail/rtc/channel/leave_call"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["channel_id", "session_id"]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.channel_call_leave>",
        endpoint_of(channel_call_leave_endpoint),
    )
}

/// `channel_call_remove_member(self, channel_id, member_id)` (rtc.py:136,
/// `@mail_route("/mail/rtc/channel/remove_member_from_call", methods=["POST"],
/// type="jsonrpc", auth="public")`). Disconnects another member from the
/// channel's RTC call.
///
/// Only the channel owner/admin (or a system administrator) may remove other
/// participants.
///
/// :param int channel_id: id of the channel hosting the call
/// :param int member_id: id of the member to disconnect from the call
fn channel_call_remove_member_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.req("channel_id")?.clone();
        let member_id = args.kwargs.int("member_id")?;
        let channel = env
            .model("discuss.channel")
            .search(&v!([v!(["id", "=", channel_id])]), 0, None, None)
            .await?;
        if channel.is_empty() {
            // raise NotFound()
            return Err(req.not_found(None));
        }
        // sudo: discuss.channel.member - reading channel_role for an access check is allowed.
        let self_member = channel.recs("self_member_id").await?.sudo(true);
        // `request.env.user._is_admin() or self_member.channel_role in ("owner", "admin")`
        let is_admin = ret_value(
            env.user().call("_is_admin", &[], &Object::new()).await?,
            "res.users._is_admin",
        )?
        .is_truthy();
        let channel_role = self_member.get("channel_role").await?;
        let role_allowed = channel_role.py_eq(&v!("owner")) || channel_role.py_eq(&v!("admin"));
        if !(is_admin || role_allowed) {
            // raise NotFound()
            return Err(req.not_found(None));
        }
        // sudo: discuss.channel.member - a moderator may disconnect another member from the call.
        // `channel.sudo().channel_member_ids.filtered(lambda m: m.id == member_id)`
        let target_member = channel
            .sudo(true)
            .recs("channel_member_ids")
            .await?
            .filtered(move |m| {
                let member_id = Id::Db(member_id);
                Box::pin(async move { Ok(m.ids().first() == Some(&member_id)) })
            })
            .await?;
        if target_member.is_empty() {
            // raise NotFound()
            return Err(req.not_found(None));
        }
        // `target_member._rtc_leave_call()` — session_id defaults to None
        target_member.call("_rtc_leave_call", &[Value::Null], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/rtc/channel/remove_member_from_call",
/// methods=["POST"], type="jsonrpc", auth="public")` route of
/// `channel_call_remove_member`.
fn channel_call_remove_member() -> Vec<Route> {
    make_mail_route(
        &["/mail/rtc/channel/remove_member_from_call"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["channel_id", "member_id"]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.channel_call_remove_member>",
        endpoint_of(channel_call_remove_member_endpoint),
    )
}

/// `channel_upgrade(self, channel_id)` (rtc.py:157, `@route
/// ("/mail/rtc/channel/upgrade_connection", methods=["POST"], type="jsonrpc",
/// auth="user")`).
fn channel_upgrade_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.req("channel_id")?.clone();
        let member = env
            .model("discuss.channel.member")
            .search(
                &v!([v!(["channel_id", "=", channel_id]), v!(["is_self", "=", true])]),
                0,
                None,
                None,
            )
            .await?;
        if member.is_empty() {
            // raise NotFound()
            return Err(req.not_found(None));
        }
        // sudo: discuss.channel.member - the authenticated member may promote their channel's call.
        let mut kwargs = Object::new();
        kwargs.insert("force".into(), Value::Bool(true));
        member.sudo(true).call("_join_sfu", &[], &kwargs).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@route("/mail/rtc/channel/upgrade_connection", methods=["POST"],
/// type="jsonrpc", auth="user")` route of `channel_upgrade` (no guest
/// context: the plain `@route`).
fn channel_upgrade() -> Vec<Route> {
    make_route(
        &["/mail/rtc/channel/upgrade_connection"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["channel_id"]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.channel_upgrade>",
        endpoint_of(channel_upgrade_endpoint),
    )
}

/// `channel_call_cancel_invitation(self, channel_id, member_ids=None)`
/// (rtc.py:165, `@mail_route("/mail/rtc/channel/cancel_call_invitation",
/// methods=["POST"], type="jsonrpc", auth="public")`).
///
/// :param member_ids: members whose invitation is to cancel
/// :type member_ids: list(int) or None
fn channel_call_cancel_invitation_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.req("channel_id")?.clone();
        let member_ids = args.kwargs.get("member_ids").cloned().unwrap_or(Value::Null);
        let channel = env
            .model("discuss.channel")
            .search(&v!([v!(["id", "=", channel_id])]), 0, None, None)
            .await?;
        if channel.is_empty() {
            // raise NotFound()
            return Err(req.not_found(None));
        }
        // sudo: discuss.channel.rtc.session - can cancel invitations in accessible channel
        let mut kwargs = Object::new();
        kwargs.insert("member_ids".into(), member_ids);
        channel.sudo(true).call("_rtc_cancel_invitations", &[], &kwargs).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/rtc/channel/cancel_call_invitation",
/// methods=["POST"], type="jsonrpc", auth="public")` route of
/// `channel_call_cancel_invitation`.
fn channel_call_cancel_invitation() -> Vec<Route> {
    make_mail_route(
        &["/mail/rtc/channel/cancel_call_invitation"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["channel_id", "member_ids"]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.channel_call_cancel_invitation>",
        endpoint_of(channel_call_cancel_invitation_endpoint),
    )
}

/// `audio_worklet_processor(self)` (rtc.py:177, `@route
/// ("/mail/rtc/audio_worklet_processor_v2", methods=["GET"], type="http",
/// auth="public", readonly=True)`). Returns a JS file that declares a
/// WorkletProcessor class in a WorkletGlobalScope, which means that it
/// cannot be added to the bundles like other assets.
fn audio_worklet_processor_endpoint<'a>(
    req: &'a Request,
    _args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        // `with file_open("mail/static/src/worklets/audio_processor.js", "rb") as f: data = f.read()`
        let mut file = file_open("mail/static/src/worklets/audio_processor.js", "rb", &[], &[])?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut data)
            .map_err(|e| OdooError::internal(format!("cannot read audio_processor.js: {e}")))?;
        let mut response = req.make_response(data, Default::default(), None, 200).await?;
        response.headers_mut().insert(
            "Content-Type",
            "application/javascript".try_into().expect("valid Content-Type value"),
        );
        response.headers_mut().insert(
            "Cache-Control",
            format!("max-age={STATIC_CACHE}").try_into().expect("valid Cache-Control value"),
        );
        Ok(response)
    })
}

/// The `@route("/mail/rtc/audio_worklet_processor_v2", methods=["GET"],
/// type="http", auth="public", readonly=True)` route of
/// `audio_worklet_processor`.
fn audio_worklet_processor() -> Vec<Route> {
    make_route(
        &["/mail/rtc/audio_worklet_processor_v2"],
        RoutingOpts::new()
            .set_option("methods", ["GET"])
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("readonly", true),
        // Python: `def audio_worklet_processor(self)` — no parameter at all
        Some(&[]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.audio_worklet_processor>",
        endpoint_of(audio_worklet_processor_endpoint),
    )
}

/// `channel_ping(self, channel_id, rtc_session_id=None,
/// check_rtc_session_ids=None)` (rtc.py:193, `@mail_route
/// ("/discuss/channel/ping", methods=["POST"], type="jsonrpc",
/// auth="public")`).
fn channel_ping_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let channel_id = args.kwargs.req("channel_id")?.clone();
        let rtc_session_id = args.kwargs.get("rtc_session_id").cloned().unwrap_or(Value::Null);
        let check_rtc_session_ids =
            args.kwargs.get("check_rtc_session_ids").cloned().unwrap_or(Value::Null);
        let member = env
            .model("discuss.channel.member")
            .search(
                &v!([v!(["channel_id", "=", channel_id]), v!(["is_self", "=", true])]),
                0,
                None,
                None,
            )
            .await?;
        if member.is_empty() {
            // raise NotFound()
            return Err(req.not_found(None));
        }
        // sudo: discuss.channel.rtc.session - member of current user can access related sessions
        let channel_member_sudo = member.sudo(true);
        if rtc_session_id.is_truthy() {
            // `domain = [("id", "=", int(rtc_session_id)), ("channel_member_id", "=", member.id)]`
            let member_id = member
                .id()?
                .as_i64()
                .ok_or_else(|| OdooError::internal("the channel member is not saved"))?;
            let domain = Domain::new(&v!([
                v!(["id", "=", py_int(&rtc_session_id)?]),
                v!(["channel_member_id", "=", member_id]),
            ]))?;
            // `channel_member_sudo.channel_id.rtc_session_ids.filtered_domain(domain).write({})`
            // — update write_date
            let channel = channel_member_sudo.recs("channel_id").await?;
            let rtc_sessions = channel.recs("rtc_session_ids").await?;
            rtc_sessions.filtered_domain(&domain).await?.write(Object::new()).await?;
        }
        // `rtc_updates = channel_member_sudo._rtc_sync_sessions(check_rtc_session_ids)`
        let rtc_updates = ret_value(
            channel_member_sudo
                .call("_rtc_sync_sessions", &[check_rtc_session_ids], &Object::new())
                .await?,
            "discuss.channel.member._rtc_sync_sessions",
        )?;
        // `rtc_updates[0]` / `rtc_updates[1]` — the (added, removed) pair
        let added = rtc_updates
            .idx(0)
            .cloned()
            .ok_or_else(|| OdooError::internal("_rtc_sync_sessions did not return [added, removed]"))?;
        let removed = rtc_updates
            .idx(1)
            .cloned()
            .ok_or_else(|| OdooError::internal("_rtc_sync_sessions did not return [added, removed]"))?;
        // `return Store().add(member.channel_id, "_store_rtc_update_fields",
        //  fields_params={"added": rtc_updates[0], "removed": rtc_updates[1]})`
        let store = new_store().await?;
        let mut fields_params = Object::new();
        fields_params.insert("added".into(), added);
        fields_params.insert("removed".into(), removed);
        let channel = member.recs("channel_id").await?;
        store
            .add(
                Some(&channel),
                Fields::Method("_store_rtc_update_fields".to_string()),
                false,
                Some(fields_params),
                false,
            )
            .await?;
        Ok(req.make_json_response(&store_as_dict(&store)?, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/channel/ping", methods=["POST"], type="jsonrpc",
/// auth="public")` route of `channel_ping`.
fn channel_ping() -> Vec<Route> {
    make_mail_route(
        &["/discuss/channel/ping"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["channel_id", "rtc_session_id", "check_rtc_session_ids"]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.channel_ping>",
        endpoint_of(channel_ping_endpoint),
    )
}

// ---------------------------------------------------------------------------
// Recording / Transcription (rtc.py:212)
// ---------------------------------------------------------------------------

/// `_get_recording_destination(self, call_history, start_ms, end_ms,
/// mimetype="application/octet-stream", user_id=None)` (rtc.py:216): return
/// the recording upload contract or raise NotFound if unsupported.
///
/// The enterprise SFU modules override this; the base controller has no
/// destination.
pub async fn _get_recording_destination(
    req: &Request,
    _call_history: &Records,
    _start_ms: &Value,
    _end_ms: &Value,
    _mimetype: &str,
    _user_id: Value,
) -> OdooResult<Value> {
    // raise NotFound()
    Err(req.not_found(None))
}

/// `int(call_history.start_dt.replace(tzinfo=UTC).timestamp() * 1000)` — the
/// call start in milliseconds (a naive UTC datetime like every Odoo
/// `Datetime` value).
pub fn call_start_ms(start_dt: chrono::NaiveDateTime) -> i64 {
    start_dt.and_utc().timestamp_millis()
}

/// The body of `_get_recording_offsets` (rtc.py:229-239) without the
/// `call_history.start_dt` read: `int(start_ms)` / `int(end_ms)` — a
/// `TypeError`/`ValueError` is a BadRequest —, then the offsets from the call
/// start.
pub fn recording_offsets(
    start_ms: &Value,
    end_ms: &Value,
    start_dt: chrono::NaiveDateTime,
) -> OdooResult<(i64, i64)> {
    let Some(start_ms) = start_ms.to_i64() else {
        // raise BadRequest() from None
        return Err(bad_request());
    };
    let Some(end_ms) = end_ms.to_i64() else {
        return Err(bad_request());
    };
    if start_ms >= end_ms {
        // raise BadRequest()
        return Err(bad_request());
    }
    let call_start = call_start_ms(start_dt);
    Ok((start_ms - call_start, end_ms - call_start))
}

/// `_get_recording_offsets(self, call_history, start_ms, end_ms)` (rtc.py:227):
/// return offsets from the call start or raise BadRequest for invalid
/// timestamps.
pub async fn _get_recording_offsets(
    call_history: &Records,
    start_ms: &Value,
    end_ms: &Value,
) -> OdooResult<(i64, i64)> {
    let start_dt = call_history
        .get("start_dt")
        .await?
        .as_datetime()
        .ok_or_else(|| OdooError::internal("discuss.call.history.start_dt is not a datetime"))?;
    recording_offsets(start_ms, end_ms, start_dt)
}

/// `get_routing(self, call_history_id, start_ms, end_ms,
/// mimetype="application/octet-stream")` (rtc.py:249, `@route
/// ("/mail/rtc/recording/<int:call_history_id>/routing", type="http",
/// auth="public", cors="*", methods=["POST"], csrf=False)`).
fn get_routing_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let call_history_id = args.path.int("call_history_id")?;
        let start_ms = args.kwargs.req("start_ms")?.clone();
        let end_ms = args.kwargs.req("end_ms")?.clone();
        let mimetype =
            args.kwargs.opt_str("mimetype")?.unwrap_or("application/octet-stream").to_string();
        // sudo: discuss.call.history - the channel JWT authenticates the SFU before allocating an upload.
        let call_history_sudo = env
            .model("discuss.call.history")
            .sudo(true)
            .search(&v!([v!(["id", "=", call_history_id])]), 0, None, None)
            .await?;
        let channel = call_history_sudo.recs("channel_id").await?;
        let claims = _check_jwt(req, &channel).await?;
        // `return request.make_json_response(self._get_recording_destination(...))`
        let destination = _get_recording_destination(
            req,
            &call_history_sudo,
            &start_ms,
            &end_ms,
            &mimetype,
            claims.get("user_id").cloned().unwrap_or(Value::Null),
        )
        .await?;
        Ok(req.make_json_response(&destination, Default::default(), None, 200).await?)
    })
}

/// The `@route("/mail/rtc/recording/<int:call_history_id>/routing",
/// type="http", auth="public", cors="*", methods=["POST"], csrf=False)` route
/// of `get_routing`.
fn get_routing() -> Vec<Route> {
    make_route(
        &["/mail/rtc/recording/<int:call_history_id>/routing"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("cors", "*")
            .set_option("csrf", false),
        // Python: `def get_routing(self, call_history_id, start_ms, end_ms, mimetype=...)`
        Some(&["start_ms", "end_ms", "mimetype"]),
        "<function odoo.addons.mail.controllers.discuss.rtc.RtcController.get_routing>",
        endpoint_of(get_routing_endpoint),
    )
}

/// The routes of `rtc.py`, in the order of the Python decorators.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(session_call_notify());
    routes.extend(session_update_and_broadcast());
    routes.extend(channel_call_join());
    routes.extend(channel_call_leave());
    routes.extend(channel_call_remove_member());
    routes.extend(channel_upgrade());
    routes.extend(channel_call_cancel_invitation());
    routes.extend(audio_worklet_processor());
    routes.extend(channel_ping());
    routes.extend(get_routing());
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// The routes of `rtc.py`, in the decorator order, compared with the
    /// Python decorators (path, methods, type, auth, cors, csrf, readonly).
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        let get = |path: &str| routes.iter().find(|route| route.path == path);

        // @route("/mail/rtc/session/notify_call_members", methods=["POST"],
        //        type="jsonrpc", auth="public") @add_guest_to_context
        let route = get("/mail/rtc/session/notify_call_members").expect("notify_call_members");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::JsonRpc));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));
        assert_eq!(route.cors, None);
        assert!(!matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(true)));

        // @mail_route("/mail/rtc/session/update_and_broadcast", methods=["POST"], type="jsonrpc", auth="public")
        let route = get("/mail/rtc/session/update_and_broadcast").expect("update_and_broadcast");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::JsonRpc));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));

        // @mail_route("/mail/rtc/channel/join_call", methods=["POST"], type="jsonrpc", auth="public")
        let route = get("/mail/rtc/channel/join_call").expect("join_call");
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::JsonRpc));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));

        // @mail_route("/mail/rtc/channel/leave_call", ...)
        let route = get("/mail/rtc/channel/leave_call").expect("leave_call");
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));

        // @mail_route("/mail/rtc/channel/remove_member_from_call", ...)
        let route = get("/mail/rtc/channel/remove_member_from_call").expect("remove_member");
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));

        // @route("/mail/rtc/channel/upgrade_connection", methods=["POST"], type="jsonrpc", auth="user")
        let route = get("/mail/rtc/channel/upgrade_connection").expect("upgrade_connection");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::JsonRpc));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::User));

        // @mail_route("/mail/rtc/channel/cancel_call_invitation", ...)
        let route = get("/mail/rtc/channel/cancel_call_invitation").expect("cancel_call_invitation");
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));

        // @route("/mail/rtc/audio_worklet_processor_v2", methods=["GET"], type="http", auth="public", readonly=True)
        let route = get("/mail/rtc/audio_worklet_processor_v2").expect("audio_worklet_processor");
        assert_eq!(route.methods, &["GET"]);
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::Http));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));
        assert!(matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(true)));

        // @mail_route("/discuss/channel/ping", ...)
        let route = get("/discuss/channel/ping").expect("channel_ping");
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::JsonRpc));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));

        // @route("/mail/rtc/recording/<int:call_history_id>/routing", type="http", auth="public", cors="*", methods=["POST"], csrf=False)
        let route = get("/mail/rtc/recording/<int:call_history_id>/routing").expect("get_routing");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::Http));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));
        assert_eq!(route.cors, Some("*"));
        assert_eq!(route.csrf, Some(false));

        // the file order of the decorators
        let paths: Vec<&str> = routes.iter().map(|route| route.path).collect();
        assert_eq!(
            paths,
            vec![
                "/mail/rtc/session/notify_call_members",
                "/mail/rtc/session/update_and_broadcast",
                "/mail/rtc/channel/join_call",
                "/mail/rtc/channel/leave_call",
                "/mail/rtc/channel/remove_member_from_call",
                "/mail/rtc/channel/upgrade_connection",
                "/mail/rtc/channel/cancel_call_invitation",
                "/mail/rtc/audio_worklet_processor_v2",
                "/discuss/channel/ping",
                "/mail/rtc/recording/<int:call_history_id>/routing",
            ]
        );
    }

    /// The unpacking of `peer_notifications`: triples only.
    #[test]
    fn test_parse_peer_notifications() {
        let value = v!([
            v!([1, v!([2, 3]), "hello"]),
            v!([4, v!([]), ""]),
        ]);
        let parsed = parse_peer_notifications(&value).unwrap();
        assert_eq!(parsed.len(), 2);
        assert!(parsed[0].0.py_eq(&v!(1)));
        assert_eq!(parsed[0].2.as_str(), Some("hello"));
        // a pair is the Python unpacking ValueError
        assert!(parse_peer_notifications(&v!([v!([1, 2])])).is_err());
        // a non-iterable item too
        assert!(parse_peer_notifications(&v!([v!(3)])).is_err());
        // a non-list body too
        assert!(parse_peer_notifications(&v!(3)).is_err());
        assert!(parse_peer_notifications(&v!("x")).is_err());
    }

    /// The `user_id` claim check: only a positive int passes (a bool or a
    /// string is the browser-session shape the check rejects).
    #[test]
    fn test_recording_user_id_is_valid() {
        assert!(recording_user_id_is_valid(&Object::new()));
        let mut claims = Object::new();
        claims.insert("user_id".to_string(), v!(2));
        assert!(recording_user_id_is_valid(&claims));
        claims.insert("user_id".to_string(), v!(0));
        assert!(!recording_user_id_is_valid(&claims));
        claims.insert("user_id".to_string(), v!(-1));
        assert!(!recording_user_id_is_valid(&claims));
        claims.insert("user_id".to_string(), Value::Bool(true));
        assert!(!recording_user_id_is_valid(&claims));
        claims.insert("user_id".to_string(), v!("2"));
        assert!(!recording_user_id_is_valid(&claims));
    }

    /// The set-chain check of the recording claims: `exp` and `iat` are
    /// required, nothing beyond `exp`, `iat`, `user_id` is allowed.
    #[test]
    fn test_has_recording_claims() {
        assert!(!has_recording_claims(&Object::new()));
        let mut claims = Object::new();
        claims.insert("exp".to_string(), v!(1));
        assert!(!has_recording_claims(&claims));
        claims.insert("iat".to_string(), v!(2));
        assert!(has_recording_claims(&claims));
        claims.insert("user_id".to_string(), v!(3));
        assert!(has_recording_claims(&claims));
        claims.insert("session_id".to_string(), v!(4));
        assert!(!has_recording_claims(&claims));
    }

    /// The registry with the mock `discuss.call.history` the offsets test
    /// reads `start_dt` from.
    fn test_env(db: &str) -> odoo_orm::environments::Environment {
        let mut registry = odoo_orm::registry::Registry::init(db, Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "discuss.call.history",
            odoo_orm::model_class::ModelMeta::new("discuss.call.history"),
        );
        use odoo_orm::fields::FieldDef;
        class.fields.insert("start_dt".into(), FieldDef::datetime("start_dt"));
        registry.set_model("discuss.call.history", Arc::new(class));
        odoo_orm::environments::Environment::detached(Arc::new(registry))
    }

    /// `_get_recording_offsets`: the offsets from the call start, and the
    /// `TypeError`/`ValueError`/ordering cases of the werkzeug `BadRequest`.
    #[tokio::test]
    async fn test_recording_offsets() {
        let env = test_env("test_db_rtc_offsets");
        let start_dt =
            chrono::NaiveDateTime::parse_from_str("2026-01-02 03:04:05", "%Y-%m-%d %H:%M:%S")
                .unwrap();
        // a new record: `set` writes the cache, no database involved
        let mut vals = Object::new();
        vals.insert("start_dt".into(), Value::Datetime(start_dt));
        let call_history = env.model("discuss.call.history").new_record(vals, None, None).await.unwrap();
        // `int(start_dt.replace(tzinfo=UTC).timestamp() * 1000)` — 2026-01-02
        // 03:04:05 UTC
        assert_eq!(call_start_ms(start_dt), 1767323045000);
        // `int("1767323050000")`, `int("1767323060000")` — the strings of an
        // HTTP form
        let offsets = _get_recording_offsets(&call_history, &v!("1767323050000"), &v!("1767323060000"))
            .await
            .unwrap();
        assert_eq!(offsets, (5000, 15000));
        // ints work as well (the JSON-RPC shape)
        let offsets =
            _get_recording_offsets(&call_history, &v!(1767323045000i64), &v!(1767323055000i64))
                .await
                .unwrap();
        assert_eq!(offsets, (0, 10000));
        // `int("abc")` → ValueError → BadRequest; a missing value → TypeError → BadRequest
        assert_eq!(
            _get_recording_offsets(&call_history, &v!("abc"), &v!(100)).await.unwrap_err().to_string(),
            bad_request().to_string()
        );
        assert_eq!(
            _get_recording_offsets(&call_history, &Value::Null, &v!(100)).await.unwrap_err().to_string(),
            bad_request().to_string()
        );
        // `start_ms >= end_ms` → BadRequest
        assert_eq!(
            _get_recording_offsets(&call_history, &v!(200), &v!(200)).await.unwrap_err().to_string(),
            bad_request().to_string()
        );
        assert_eq!(
            _get_recording_offsets(&call_history, &v!(201), &v!(200)).await.unwrap_err().to_string(),
            bad_request().to_string()
        );
    }
}
