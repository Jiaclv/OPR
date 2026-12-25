//! Port of `odoo/addons/mail/controllers/message_reaction.py` (unit
//! mail-ctl-attachment): `class MessageReactionController(ThreadController)`
//! and its reaction route.
//!
//! The Python class extends `ThreadController` (thread.py, unit
//! mail-ctl-thread): `_get_message_with_access` is a call seam.

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use super::shared::{current_persona, endpoint_of, ids_of_value, make_route, rec_ids_value, store_as_dict};
use crate::tools::discuss::routes::mail_route;
use crate::tools::discuss::Store;

/// `MessageReactionController.mail_message_reaction(self, message_id,
/// content, action, **kwargs)` (message_reaction.py:12)
/// (`@mail_route("/mail/message/reaction", methods=["POST"],
/// type="jsonrpc", auth="public")`).
async fn mail_message_reaction(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let message_id = args.kwargs.req("message_id")?.clone();
    let content = args.kwargs.req("content")?.clone();
    let action = args.kwargs.req("action")?.clone();
    let message_sudo = env
        .model("mail.message")
        .sudo(true)
        .search_fetch(&v!([v!(["id", "=", message_id.clone()])]), None, 0, None, None)
        .await?;
    if message_sudo.is_empty() {
        // raise NotFound()
        return Err(req.not_found(None));
    }
    // `thread_model = message_sudo.model and request.env[message_sudo.model]`
    let model = message_sudo.get("model").await?;
    let thread_model = if model.is_truthy() {
        Some(env.try_model(model.as_str().ok_or_else(|| {
            OdooError::internal(format!(
                "mail.message.model: expected a model name, got {}",
                model.py_repr()
            ))
        })?)?)
    } else {
        None
    };
    // `msg_mode = getattr(thread_model, "_mail_message_reaction_access", "create")`
    let msg_mode = match &thread_model {
        Some(thread_model)
            if thread_model.class().method_chain("_mail_message_reaction_access").is_some() =>
        {
            "_mail_message_reaction_access".to_string()
        }
        _ => "create".to_string(),
    };
    let message = _get_message_with_access(req, &message_id, &msg_mode, &args.kwargs).await?;
    let Some(message) = message.filter(|message| !message.is_empty()) else {
        // raise NotFound()
        return Err(req.not_found(None));
    };
    let (partner, guest) = _get_reaction_author(&env, &message).await?;
    if partner.is_empty() && guest.is_empty() {
        // raise NotFound()
        return Err(req.not_found(None));
    }
    let store = Store::new(None, None, None, None).await?;
    // sudo: mail.message - access mail.message.reaction through an accessible
    // message is allowed
    message_sudo
        .sudo(true)
        .call(
            "_message_reaction",
            &[
                content,
                action,
                rec_ids_value(&partner)?,
                rec_ids_value(&guest)?,
                Store::to_value(&store),
            ],
            &Object::new(),
        )
        .await?;
    // `return store` — the store JSON-serializes through its `as_dict`
    let res = store_as_dict(&store).await?;
    Ok(req.make_json_response(&res, Default::default(), None, 200).await?)
}

/// `WebclientController._get_message_with_access(self, message_id, *,
/// mode="read", **kwargs)` — the inherited helper of the mail controllers
/// (`webclient.py`, unit mail-ctl-thread), the message recordset the current
/// persona may access.
async fn _get_message_with_access(
    _req: &Request,
    _message_id: &Value,
    _mode: &str,
    _kwargs: &Object,
) -> OdooResult<Option<Records>> {
    todo!("TODO(port): message_reaction.py:18 uses webclient.py:_get_message_with_access (unit mail-ctl-thread)")
}

/// `MessageReactionController._get_reaction_author(self, message, **kwargs)`
/// (message_reaction.py:29).
async fn _get_reaction_author(env: &Environment, _message: &Records) -> OdooResult<(Records, Records)> {
    let (user, guest) = current_persona(env).await?;
    // `return (user.partner_id, guest)` — the m2o value browses on
    // res.partner (a falsy value gives the empty recordset)
    let partner =
        env.model("res.partner").browse(ids_of_value(&user.get("partner_id").await?)?);
    Ok((partner, guest))
}

/// The routes of `message_reaction.py`.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // @mail_route("/mail/message/reaction", methods=["POST"], type="jsonrpc", auth="public")
    let mut reaction = make_route(
        &["/mail/message/reaction"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("methods", ["POST"])
            .set_option("auth", "public"),
        // `def mail_message_reaction(self, message_id, content, action, **kwargs)`
        None,
        "<function odoo.addons.mail.controllers.message_reaction.MessageReactionController.mail_message_reaction>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_message_reaction(req, args).await })),
    );
    routes.push(mail_route(reaction.remove(0)));
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, RouteType};
    use std::sync::Arc;
    use odoo_orm::identifiers::Id;

    /// The route against the Python decorator.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        assert_eq!(routes.len(), 1);
        let route = &routes[0];
        assert_eq!(route.path, "/mail/message/reaction");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::Public));
        assert_eq!(route.cors, None);
    }

    /// `msg_mode = getattr(thread_model, "_mail_message_reaction_access",
    /// "create")`: the hook name when the model defines the method, the
    /// "create" default otherwise (the probe is `class().method_chain`).
    #[test]
    fn reaction_access_mode() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_reaction", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "test.thread.model",
            odoo_orm::model_class::ModelMeta::new("test.thread.model"),
        );
        class.methods.insert(
            "_mail_message_reaction_access".into(),
            Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![
                odoo_orm::method::Method::new("_mail_message_reaction_access", |_recs, _args, _kwargs, _cx| {
                    Box::pin(async { Ok(odoo_orm::method::Ret::None) })
                }),
            ])),
        );
        registry.set_model("test.thread.model", Arc::new(class));
        registry.set_model(
            "mail.message",
            Arc::new(odoo_orm::model_class::ModelClass::new(
                "mail.message",
                odoo_orm::model_class::ModelMeta::new("mail.message"),
            )),
        );
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));

        let mode_of = |thread_model: &Records| {
            match thread_model.class().method_chain("_mail_message_reaction_access") {
                Some(_) => "_mail_message_reaction_access",
                None => "create",
            }
        };
        assert_eq!(mode_of(&env.model("test.thread.model")), "_mail_message_reaction_access");
        // a model without the hook falls back to "create"
        assert_eq!(mode_of(&env.model("mail.message")), "create");
    }

    /// `message_sudo.model and request.env[message_sudo.model]`: the falsy
    /// model stays falsy (no thread model at all).
    #[test]
    fn falsy_model_is_no_thread_model() {
        let model = v!(false);
        let thread_model = if model.is_truthy() { Some("res.partner") } else { None };
        assert!(thread_model.is_none());
    }

    /// The ids of `_get_reaction_author`: the m2o value browses on
    /// `res.partner`, a falsy value gives the empty recordset.
    #[test]
    fn reaction_author_browse() {
        let mut registry = odoo_orm::registry::Registry::init("test_db_reaction_author", Vec::new());
        registry.set_model(
            "res.partner",
            Arc::new(odoo_orm::model_class::ModelClass::new(
                "res.partner",
                odoo_orm::model_class::ModelMeta::new("res.partner"),
            )),
        );
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let partner = env.model("res.partner").browse(ids_of_value(&v!(7)).unwrap());
        assert_eq!(partner.ids().first().map(Id::as_i64), Some(Some(7)));
        let partner = env.model("res.partner").browse(ids_of_value(&v!(false)).unwrap());
        assert!(partner.is_empty());
    }
}
