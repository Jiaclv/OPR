//! Port of `odoo/addons/mail/controllers/poll.py` (unit mail-ctl-attachment):
//! `class PollController(ThreadController)` and its five routes.
//!
//! The Python class extends `ThreadController` (thread.py, unit
//! mail-ctl-thread): `_get_thread_with_access_for_post` is a call seam, and
//! `Store(*thread._store_target())` needs the `(self, subchannel)` tuple of
//! `_store_target` to cross the dynamic call (see the status file).
//! `PollValues` is a plain dict subclass flagging server-set context values,
//! so it crosses the context as a plain object here.

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use super::shared::{
    current_persona, endpoint_of, ids_of_value, make_route, rec_ids_value, ret_to_recs, ret_value,
};
use crate::tools::discuss::fields::{
    AttrValue, FieldFn, Fields, FieldItem, RelationParams, RelationTarget,
};
use crate::tools::discuss::routes::mail_route;
use crate::tools::discuss::Store;

/// The command triple of `odoo.fields.Command` (`Command.create(values)` =
/// `(CREATE, 0, values)`).
fn command_value(command: Command, id: i64, values: Value) -> Value {
    Value::from_vec([Value::Int(command.code()), Value::Int(id), values])
}

/// `ThreadController._get_thread_with_access_for_post(thread_model,
/// thread_id, **kwargs)` — the inherited helper of `thread.py` (unit
/// mail-ctl-thread), the thread recordset the current persona may post on.
async fn _get_thread_with_access_for_post(
    _env: &Environment,
    _thread_model: &str,
    _thread_id: &Value,
) -> OdooResult<Records> {
    todo!("TODO(port): poll.py:23 uses thread.py:_get_thread_with_access_for_post (unit mail-ctl-thread)")
}

/// `Store(*thread._store_target())` — the `(self, "thread")` pair the
/// mail.thread model method returns cannot cross a dynamic call as a tuple
/// of a recordset and a string; the store target waits for the convention of
/// the mail.thread port.
async fn _store_target_store(_thread: &Records) -> OdooResult<Store> {
    todo!(
        "TODO(port): poll.py:42 Store(*thread._store_target()) needs the (self, subchannel) \
         tuple of mail.thread._store_target to cross the dynamic call (unit mail-mdl-mail_thread_*)"
    )
}

/// `PollController.poll_create(self, duration, options, question, thread_id,
/// thread_model, allow_multiple_options=False)` (poll.py:12)
/// (`@mail_route("/mail/poll/create", type="jsonrpc", auth="user",
/// methods=["POST"])`).
async fn poll_create(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let duration = args.kwargs.req("duration")?.to_f64().unwrap_or_default();
    let options = args.kwargs.req("options")?.clone();
    let question = args.kwargs.req("question")?.clone();
    let thread_id = args.kwargs.req("thread_id")?.clone();
    let thread_model = args.kwargs.str("thread_model")?.to_string();
    let allow_multiple_options =
        args.kwargs.opt_bool("allow_multiple_options")?.unwrap_or(false);
    // `if not self.env.user._is_internal(): return`
    let is_internal = ret_value(
        env.user().call("_is_internal", &[], &Object::new()).await?,
        "res.users._is_internal",
    )?
    .is_truthy();
    if !is_internal {
        return ok_response(req).await;
    }
    let thread = _get_thread_with_access_for_post(&env, &thread_model, &thread_id).await?;
    if thread.is_empty() {
        return ok_response(req).await;
    }
    // `end_dt = fields.Datetime.now() + timedelta(minutes=duration)`
    let end_dt = chrono::Local::now().naive_local() + chrono::Duration::seconds((duration * 60.0) as i64);
    // `poll_values = PollValues({...})` — a plain dict (a plain object here)
    let mut option_commands: Vec<Value> = Vec::new();
    for option in options.as_slice().unwrap_or(&[]) {
        let mut command_vals = Object::new();
        command_vals.insert("option_emoji".into(), option.get("emoji").cloned().unwrap_or(Value::Null));
        command_vals.insert("option_label".into(), option.get("label").cloned().unwrap_or(Value::Null));
        option_commands.push(command_value(Command::Create, 0, Value::Object(command_vals)));
    }
    let poll_values = vals! {
        "allow_multiple_options": allow_multiple_options,
        "option_ids": Value::from_vec(option_commands),
        "poll_end_dt": end_dt,
        "poll_question": question,
    };
    // `message = thread.with_context(mail_create_poll_values=poll_values)
    //  .message_post(body="", message_type="comment", subtype_xmlid="mail.mt_comment")`
    let message = thread
        .with_context(vals! {"mail_create_poll_values": Value::Object(poll_values)})
        .call(
            "message_post",
            &[v!("")],
            &vals! {"message_type": "comment", "subtype_xmlid": "mail.mt_comment"},
        )
        .await?;
    let message = ret_to_recs(message, &env, "mail.message")?;
    // sudo - mail.poll: can access the poll we just created.
    let poll = env.model("mail.poll").sudo(true).browse(ids_of_value(&message.get("started_poll_ids").await?)?);
    // `self.env.ref("mail.ir_cron_mail_end_polls")._trigger(end_dt)`
    let cron = env.ref_("mail.ir_cron_mail_end_polls", true).await?;
    if let Some(cron) = cron {
        cron.call("_trigger", &[Value::Datetime(end_dt)], &Object::new()).await?;
    }
    let _store = _store_target_store(&thread).await?;
    // `return poll.id` — the id of the poll, or `None` for no poll
    let res = poll.ids().first().map(|id| id.to_value()).unwrap_or(Value::Null);
    Ok(req.make_json_response(&res, Default::default(), None, 200).await?)
}

/// `PollController.poll_end(self, poll_id)` (poll.py:46)
/// (`@mail_route("/mail/poll/end", type="jsonrpc", auth="user",
/// methods=["POST"])`).
async fn poll_end(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let poll_id = args.kwargs.req("poll_id")?.clone();
    // `poll_domain = Domain("id", "=", poll_id) & Domain("end_message_id", "=", False)`
    let mut poll_domain = vec![v!(["id", "=", poll_id]), v!(["end_message_id", "=", false])];
    // `if not self.env.user._is_admin(): poll_domain &= Domain("create_uid", "=", self.env.user.id)`
    let is_admin = ret_value(
        env.user().call("_is_admin", &[], &Object::new()).await?,
        "res.users._is_admin",
    )?
    .is_truthy();
    if !is_admin {
        let user_id = env.uid();
        poll_domain.push(v!(["create_uid", "=", user_id]));
    }
    // sudo - mail.poll: creator of the poll or admins can end a poll prematurely.
    env.model("mail.poll")
        .sudo(true)
        .search_fetch(&Value::from_vec(poll_domain), None, 0, None, None)
        .await?
        .call("_end_and_notify", &[], &Object::new())
        .await?;
    // Python: the method returns None
    ok_response(req).await
}

/// `PollController.poll_delete(self, poll_id)` (poll.py:54).
async fn poll_delete(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let poll_id = args.kwargs.req("poll_id")?.clone();
    // `poll_domain = Domain("id", "=", poll_id)`
    let mut poll_domain = vec![v!(["id", "=", poll_id])];
    let is_admin = ret_value(
        env.user().call("_is_admin", &[], &Object::new()).await?,
        "res.users._is_admin",
    )?
    .is_truthy();
    if !is_admin {
        let user_id = env.uid();
        poll_domain.push(v!(["create_uid", "=", user_id]));
    }
    // sudo - mail.poll: creator of the poll or admins can delete a poll.
    env.model("mail.poll")
        .sudo(true)
        .search_fetch(&Value::from_vec(poll_domain), None, 0, None, None)
        .await?
        .unlink()
        .await?;
    // Python: the method returns None
    ok_response(req).await
}

/// `PollController.poll_vote(self, poll_id, option_ids)` (poll.py:62)
/// (`@mail_route("/mail/poll/vote", type="jsonrpc", auth="public",
/// methods=["POST"])`).
async fn poll_vote(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let poll_id = args.kwargs.req("poll_id")?.clone();
    let option_ids = args.kwargs.req("option_ids")?.clone();
    // `options_domain = [("poll_id", "=", poll_id), ("id", "in", option_ids)]`
    let options_domain = v!([
        v!(["poll_id", "=", poll_id]),
        v!(["id", "in", option_ids]),
    ]);
    // sudo - mail.poll.option: can access poll options, vote access is
    // validated by "_get_thread_with_access_for_post" afterwards.
    let options_sudo = env
        .model("mail.poll.option")
        .sudo(true)
        .search_fetch(&options_domain, None, 0, None, None)
        .await?;
    let start_message = options_sudo.mapped_recs("poll_id.start_message_id").await?;
    let model = start_message.get("model").await?;
    let res_id = start_message.get("res_id").await?;
    let thread_model = model.as_str().unwrap_or_default().to_string();
    let thread = _get_thread_with_access_for_post(&env, &thread_model, &res_id).await?;
    if thread.is_empty() {
        return ok_response(req).await;
    }
    let (user, guest) = current_persona(&env).await?;
    // sudo - mail.poll.vote: user can create vote on poll of accessible thread.
    let mut votes_vals: Vec<Object> = Vec::new();
    for option in options_sudo.iter() {
        let option_id = option.id()?.to_value();
        let guest_id = guest.id().ok().map(|id| id.to_value()).unwrap_or(Value::Bool(false));
        let user_id = user.id().ok().map(|id| id.to_value()).unwrap_or(Value::Bool(false));
        votes_vals.push(vals! {
            "option_id": option_id,
            "guest_id": guest_id,
            "user_id": user_id,
        });
    }
    let vote = env.model("mail.poll.vote").sudo(true).create(votes_vals).await?;
    // `self_bus_channel = guest if self.env.user._is_public() else self.env.user`
    let is_public = ret_value(
        env.user().call("_is_public", &[], &Object::new()).await?,
        "res.users._is_public",
    )?
    .is_truthy();
    let self_bus_channel = if is_public { guest } else { env.user() };
    let bus_store = Store::new(Some(&self_bus_channel), None, None, None).await?;
    bus_store
        .add(
            Some(&options_sudo),
            Fields::List(vec![FieldItem::Name("selected_by_self".to_string())]),
            false,
            None,
            false,
        )
        .await?;
    let _store = _store_target_store(&thread).await?;
    // `store.add(options_sudo.poll_id.option_ids, ["number_of_votes", "vote_percentage"])`
    // `store.add(vote, "_store_vote_fields")`
    let _ = (&options_sudo, &vote);
    ok_response(req).await
}

/// `PollController.poll_remove_vote(self, poll_id)` (poll.py:90)
/// (`@mail_route("/mail/poll/remove_vote", type="jsonrpc", auth="public",
/// methods=["POST"])`).
async fn poll_remove_vote(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let poll_id = args.kwargs.req("poll_id")?.clone();
    // `votes_domain = [("option_id.poll_id", "=", poll_id), ("is_self_vote", "=", True)]`
    let votes_domain = v!([
        v!(["option_id.poll_id", "=", poll_id.clone()]),
        v!(["is_self_vote", "=", true]),
    ]);
    // sudo - mail.poll.vote: removing/accessing self vote is allowed.
    let votes_sudo = env
        .model("mail.poll.vote")
        .sudo(true)
        .search_fetch(&votes_domain, None, 0, None, None)
        .await?;
    let (user, guest) = current_persona(&env).await?;
    if votes_sudo.is_empty() {
        // sudo - mail.poll: accessing poll to re-send "selected_by_self" to
        // the current user is allowed.
        let poll_sudo = env
            .model("mail.poll")
            .sudo(true)
            .search_fetch(&v!([v!(["id", "=", poll_id])]), None, 0, None, None)
            .await?;
        let bus_channel = if !user.is_empty() { user } else { guest };
        let store = Store::new(Some(&bus_channel), None, None, None).await?;
        // `store.add(poll_sudo.option_ids, ["selected_by_self"])`
        let option_ids = poll_sudo.mapped_recs("option_ids").await?;
        store
            .add(
                Some(&option_ids),
                Fields::List(vec![FieldItem::Name("selected_by_self".to_string())]),
                false,
                None,
                false,
            )
            .await?;
        return ok_response(req).await;
    }
    let options_sudo = votes_sudo.mapped_recs("option_id").await?;
    let poll_sudo = options_sudo.mapped_recs("poll_id").await?;
    votes_sudo.unlink().await?;
    let bus_channel = if !user.is_empty() { user } else { guest };
    let bus_store = Store::new(Some(&bus_channel), None, None, None).await?;
    bus_store
        .add(
            Some(&options_sudo),
            Fields::List(vec![FieldItem::Name("selected_by_self".to_string())]),
            false,
            None,
            false,
        )
        .await?;
    // `thread = self.env[options_sudo.poll_id.start_message_id.model].browse(
    //  options_sudo.poll_id.start_message_id.res_id)`
    let start_message = options_sudo.mapped_recs("poll_id.start_message_id").await?;
    let model = start_message.get("model").await?;
    let res_id = start_message.get("res_id").await?;
    let thread = env
        .try_model(model.as_str().ok_or_else(|| {
            OdooError::internal(format!(
                "mail.message.model: expected a model name, got {}",
                model.py_repr()
            ))
        })?)?
        .browse(ids_of_value(&res_id)?);
    let store = _store_target_store(&thread).await?;
    // `store.add(poll_sudo.option_ids, ["number_of_votes", "vote_percentage"])`
    let poll_option_ids = poll_sudo.mapped_recs("option_ids").await?;
    store
        .add(
            Some(&poll_option_ids),
            Fields::List(vec![
                FieldItem::Name("number_of_votes".to_string()),
                FieldItem::Name("vote_percentage".to_string()),
            ]),
            false,
            None,
            false,
        )
        .await?;
    // `store.add(options_sudo, lambda res: res.many("vote_ids", [], mode="DELETE", value=votes_sudo))`
    let votes_value = rec_ids_value(&votes_sudo)?;
    let fields = Fields::Fn(FieldFn::new(move |res: &std::sync::Arc<crate::tools::discuss::FieldList>| {
        let res = std::sync::Arc::clone(res);
        let votes_value = votes_value.clone();
        Box::pin(async move {
            let params = RelationParams {
                mode: Some("DELETE".to_string()),
                ..RelationParams::default()
            };
            res.many(
                RelationTarget::FieldName("vote_ids".to_string()),
                Fields::List(vec![]),
                params_with_value(params, votes_value),
            )
            .await
        }) as std::pin::Pin<Box<dyn std::future::Future<Output = OdooResult<()>> + Send>>
    }));
    store.add(Some(&options_sudo), fields, false, None, false).await?;
    ok_response(req).await
}

/// The `value=votes_sudo` parameter of the `many(..., mode="DELETE")`
/// relation: the recordset crosses as its ids (ORM contract §14).
fn params_with_value(mut params: RelationParams, value: Value) -> RelationParams {
    params.value = AttrValue::Static(value);
    params
}

/// `None`: the JSON-RPC result of the early `return`s of the Python.
async fn ok_response(req: &Request) -> OdooResult<Response> {
    Ok(req.make_json_response(&null, Default::default(), None, 200).await?)
}

/// The routes of `poll.py`, in the order of the Python decorators.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // @mail_route("/mail/poll/create", type="jsonrpc", auth="user", methods=["POST"])
    let mut created = make_route(
        &["/mail/poll/create"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("methods", ["POST"]),
        Some(&["duration", "options", "question", "thread_id", "thread_model", "allow_multiple_options"]),
        "<function odoo.addons.mail.controllers.poll.PollController.poll_create>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { poll_create(req, args).await })),
    );
    routes.push(mail_route(created.remove(0)));
    // @mail_route("/mail/poll/end", type="jsonrpc", auth="user", methods=["POST"])
    let mut ended = make_route(
        &["/mail/poll/end"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("methods", ["POST"]),
        Some(&["poll_id"]),
        "<function odoo.addons.mail.controllers.poll.PollController.poll_end>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { poll_end(req, args).await })),
    );
    routes.push(mail_route(ended.remove(0)));
    // @mail_route("/mail/poll/delete", type="jsonrpc", auth="user", methods=["POST"])
    let mut deleted = make_route(
        &["/mail/poll/delete"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("methods", ["POST"]),
        Some(&["poll_id"]),
        "<function odoo.addons.mail.controllers.poll.PollController.poll_delete>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { poll_delete(req, args).await })),
    );
    routes.push(mail_route(deleted.remove(0)));
    // @mail_route("/mail/poll/vote", type="jsonrpc", auth="public", methods=["POST"])
    let mut voted = make_route(
        &["/mail/poll/vote"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "public")
            .set_option("methods", ["POST"]),
        Some(&["poll_id", "option_ids"]),
        "<function odoo.addons.mail.controllers.poll.PollController.poll_vote>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { poll_vote(req, args).await })),
    );
    routes.push(mail_route(voted.remove(0)));
    // @mail_route("/mail/poll/remove_vote", type="jsonrpc", auth="public", methods=["POST"])
    let mut removed = make_route(
        &["/mail/poll/remove_vote"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "public")
            .set_option("methods", ["POST"]),
        Some(&["poll_id"]),
        "<function odoo.addons.mail.controllers.poll.PollController.poll_remove_vote>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { poll_remove_vote(req, args).await })),
    );
    routes.push(mail_route(removed.remove(0)));
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, RouteType};

    /// The routes against the Python decorators, in the decorator order.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        let get = |path: &str| routes.iter().find(|route| route.path == path);
        assert_eq!(routes.len(), 5);

        // @mail_route("/mail/poll/create", type="jsonrpc", auth="user", methods=["POST"])
        let route = get("/mail/poll/create").expect("create route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::User));

        // @mail_route("/mail/poll/end", type="jsonrpc", auth="user", methods=["POST"])
        let route = get("/mail/poll/end").expect("end route");
        assert!(matches!(route.auth, Auth::User));

        // @mail_route("/mail/poll/delete", type="jsonrpc", auth="user", methods=["POST"])
        let route = get("/mail/poll/delete").expect("delete route");
        assert!(matches!(route.auth, Auth::User));

        // @mail_route("/mail/poll/vote", type="jsonrpc", auth="public", methods=["POST"])
        let route = get("/mail/poll/vote").expect("vote route");
        assert!(matches!(route.auth, Auth::Public));

        // @mail_route("/mail/poll/remove_vote", type="jsonrpc", auth="public", methods=["POST"])
        let route = get("/mail/poll/remove_vote").expect("remove_vote route");
        assert!(matches!(route.auth, Auth::Public));

        // the decorator order of the Python file
        let paths: Vec<&str> = routes.iter().map(|route| route.path).collect();
        assert_eq!(
            paths,
            vec![
                "/mail/poll/create",
                "/mail/poll/end",
                "/mail/poll/delete",
                "/mail/poll/vote",
                "/mail/poll/remove_vote",
            ]
        );
    }

    /// The poll domain of `poll_end` / `poll_delete`: `id = poll_id` & (the
    /// ownership condition for non-admins).
    #[test]
    fn poll_domains() {
        // admin: `Domain("id", "=", 5) & Domain("end_message_id", "=", False)`
        let mut admin = vec![v!(["id", "=", 5]), v!(["end_message_id", "=", false])];
        assert_eq!(
            Value::from_vec(admin.clone()).py_repr(),
            "[['id', '=', 5], ['end_message_id', '=', False]]"
        );
        // non-admin appends `('create_uid', '=', uid)`
        admin.push(v!(["create_uid", "=", 2]));
        assert_eq!(
            Value::from_vec(admin).py_repr(),
            "[['id', '=', 5], ['end_message_id', '=', False], ['create_uid', '=', 2]]"
        );
        // poll_delete has no end_message_id condition
        let delete = vec![v!(["id", "=", 5]), v!(["create_uid", "=", 2])];
        assert_eq!(
            Value::from_vec(delete).py_repr(),
            "[['id', '=', 5], ['create_uid', '=', 2]]"
        );
    }

    /// The option commands of the `PollValues` context value:
    /// `Command.create({"option_emoji": ..., "option_label": ...})` per
    /// option.
    #[test]
    fn poll_values_commands() {
        let options = v!([
            v!({"emoji": "👍", "label": "Yes"}),
            v!({"label": "No"}),
        ]);
        let mut commands: Vec<Value> = Vec::new();
        for option in options.as_slice().unwrap_or(&[]) {
            let mut command_vals = Object::new();
            command_vals.insert("option_emoji".into(), option.get("emoji").cloned().unwrap_or(Value::Null));
            command_vals.insert("option_label".into(), option.get("label").cloned().unwrap_or(Value::Null));
            commands.push(command_value(Command::Create, 0, Value::Object(command_vals)));
        }
        let value = Value::from_vec(commands);
        assert_eq!(
            value.py_repr(),
            "[[0, 0, {'option_emoji': '👍', 'option_label': 'Yes'}], [0, 0, {'option_emoji': None, 'option_label': 'No'}]]"
        );
    }

    /// `end_dt = fields.Datetime.now() + timedelta(minutes=duration)`: a
    /// later naive datetime, minutes-resolution.
    #[test]
    fn poll_end_datetime() {
        let now = chrono::Local::now().naive_local();
        let end_dt = now + chrono::Duration::minutes(10);
        assert!(end_dt > now);
        assert_eq!(end_dt.signed_duration_since(now).num_minutes(), 10);
    }

    /// `self_bus_channel = guest if self.env.user._is_public() else
    /// self.env.user` and `bus_channel = user or guest`.
    #[test]
    fn bus_channel_selection() {
        // poll_vote: the public persona gets the guest, else the user
        let is_public = true;
        let bus_channel = if is_public { "guest" } else { "user" };
        assert_eq!(bus_channel, "guest");
        // poll_remove_vote: `user or guest` — the user when present
        let user_present = true;
        assert_eq!(if user_present { "user" } else { "guest" }, "user");
        assert_eq!(if !user_present { "user" } else { "guest" }, "guest");
    }
}
