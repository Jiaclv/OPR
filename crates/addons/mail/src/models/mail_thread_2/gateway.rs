//! The mail gateway entry points of `mail.thread` (`mail_thread.py:1172-1576`):
//! `message_route`, `_message_route_process` and `message_process`.
//!
//! The routes of the gateway are the `(model, thread_id, custom_values,
//! user_id, alias)` tuples; the alias recordset travels as its id through the
//! `Value` boundary, like the recordsets Python keeps inside `message_dict`
//! (`bounced_message`, `bounced_partner`). Within this unit the methods call
//! each other through the typed bodies below, so the in-place updates of
//! `message_dict` (`author_id`, the popped keys) propagate exactly like the
//! Python dict mutations do.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::CursorSqlExt;

use super::shared::{
    db_id, db_ids_of_value, has_method, ret_value, routes_of_value, routes_to_value, Route,
    RouteCheck,
};
use super::routing::{
    detect_loop_headers_impl, detect_loop_sender_impl, detect_write_to_catchall_impl,
    routing_check_route_impl, routing_handle_bounce_impl, routing_reset_bounce_impl,
};

/// `_logger = logging.getLogger(__name__)` (mail_thread.py:67), through the
/// `log` crate.
fn log_info(message: impl std::fmt::Display) {
    log::info!(target: "odoo.addons.mail.models.mail_thread", "{message}");
}

/// The user id a `_mail_find_user_for_gateway` result carries (`... .id or
/// self.env.uid`).
async fn gateway_user_id(recs: &Records, found_user: Ret) -> OdooResult<i64> {
    let user_id = match found_user {
        Ret::Records(user) => {
            if user.is_empty() {
                None
            } else {
                user.int_ids()?.first().copied().filter(|id| *id != 0)
            }
        }
        Ret::None => None,
        Ret::Value(value) => value.as_i64().filter(|id| *id != 0),
    };
    Ok(user_id.unwrap_or_else(|| recs.env().uid()))
}

method! {
    /// `message_route(self, message, message_dict, model=None, thread_id=None,
    /// custom_values=None)` (mail_thread.py:1173): attempt to figure out the
    /// correct target model, thread_id, custom_values and user_id to use for an
    /// incoming message. Multiple values may be returned, if a message had
    /// multiple recipients matching existing mail.aliases, for example.
    ///
    /// The following heuristics are used, in this order:
    ///
    ///  * if the message replies to an existing thread by having a Message-Id
    ///    that matches an existing mail_message.message_id, we take the original
    ///    message model/thread_id pair and ignore custom_value as no creation will
    ///    take place;
    ///  * look for a mail.alias entry matching the message recipients and use the
    ///    corresponding model, thread_id, custom_values and user_id. This could
    ///    lead to a thread update or creation depending on the alias;
    ///  * fallback on provided ``model``, ``thread_id`` and ``custom_values``;
    ///  * raise an exception as no route has been found
    ///
    /// :return: list of routes [(model, thread_id, custom_values, user_id, alias)]
    ///
    /// :raises: ValueError, TypeError
    pub async fn message_route(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        let model: Option<String> = p.opt("model")?;
        let thread_id: Option<i64> = p.opt("thread_id")?;
        let custom_values: Option<Object> = p.opt("custom_values")?;
        p.done()?;
        let mut message_dict = Object::from_value(&message_dict_value)?;
        let routes = message_route_impl(recs, &message, &mut message_dict, model, thread_id, custom_values).await?;
        Ok(Ret::Value(routes_to_value(&routes)))
    }
}

/// The body of [`message_route`], shared with `message_process` (which keeps
/// the mutations of `message_dict`).
pub(super) async fn message_route_impl(
    recs: &Records,
    message: &Value,
    message_dict: &mut Object,
    model: Option<String>,
    thread_id: Option<i64>,
    custom_values: Option<Object>,
) -> OdooResult<Vec<Route>> {
    // Python: `if not isinstance(message, EmailMessage): raise TypeError(...)` —
    // the message crosses the `Value` boundary as raw RFC 2822 bytes (the ported
    // `ir.mail_server` convention), so the type check is dropped.
    let catchall_domains_allowed_str = ret_value(
        recs.env()
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[v!("mail.catchall.domain.allowed")], &Object::new())
            .await?,
        "ir.config_parameter.get_str",
    )?
    .to_string();
    let mut catchall_domains_allowed: Vec<String> = catchall_domains_allowed_str
        .split(',')
        .filter(|domain| !domain.is_empty())
        .map(str::to_string)
        .collect();
    if !catchall_domains_allowed.is_empty() {
        let alias_domains = recs.env().model("mail.alias.domain").search(&v!([]), 0, None, None).await?;
        for name in alias_domains.mapped("name").await? {
            catchall_domains_allowed.push(name.to_string());
        }
    }
    // `_filter_excluded_local_part(email)`: the local part, or a falsy value
    let filter_excluded_local_part = |email: &str| -> Option<String> {
        let (left, domain) = match email.split_once('@') {
            Some((left, domain)) => (left, domain),
            None => (email, ""),
        };
        if domain.is_empty() {
            return None;
        }
        if !catchall_domains_allowed.is_empty()
            && !catchall_domains_allowed.iter().any(|allowed| allowed == domain)
        {
            return None;
        }
        Some(left.to_string())
    };

    let fallback_model = model.clone();

    // handle bounce: verify whether this is a bounced email and use it to
    // collect bounce data and update notifications for customers
    if message_dict.get("is_bounce").is_some_and(Value::is_truthy) {
        routing_handle_bounce_impl(recs, message, message_dict).await?;
        return Ok(Vec::new());
    }
    routing_reset_bounce_impl(recs, message_dict).await?;

    // get email.message.Message variables for future processing
    let message_id = message_dict
        .get("message_id")
        .map(|value| value.to_string())
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'message_id' key"))?;

    // compute references to find if message is a reply to an existing thread
    let references = message_dict
        .get("references")
        .cloned()
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'references' key"))?;
    let in_reply_to = message_dict
        .get("in_reply_to")
        .cloned()
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'in_reply_to' key"))?;
    let thread_references = if references.is_truthy() { references } else { in_reply_to };
    let mut msg_references: Vec<String> = odoo_tools::mail::unfold_references(&thread_references.to_string())
        .into_iter()
        .filter(|reference| !reference.contains("reply_to"))
        .map(|reference| reference.trim().to_string())
        .collect();
    // avoid creating a gigantic query by limiting the number of references taken
    // into account. newer msg_ids are *appended* to References as per RFC5322
    // §3.6.4, so we should generally find a match just with the last entry
    // (equal to `In-Reply-To`). 32 refs seems large enough, we've seen
    // performance degrade with 100+ refs.
    let start = msg_references.len().saturating_sub(32);
    let msg_references: Vec<String> = msg_references.split_off(start);
    let replying_to_msg = if !msg_references.is_empty() {
        recs.env()
            .model("mail.message")
            .sudo(true)
            .search(
                &v!([v!(["message_id", "in", msg_references.iter().map(String::as_str).collect::<Vec<_>>()])]),
                0,
                Some(1),
                Some("id desc"),
            )
            .await?
    } else {
        recs.env().model("mail.message")
    };
    let mut is_a_reply = !replying_to_msg.is_empty();
    let reply_model_value = replying_to_msg.get("model").await?;
    let mut reply_model: Option<String> = if reply_model_value.is_truthy() {
        Some(reply_model_value.to_string())
    } else {
        None
    };
    let mut reply_thread_id = replying_to_msg.get("res_id").await?.as_i64();

    // author and recipients
    let email_from = message_dict
        .get("email_from")
        .map(|value| value.to_string())
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'email_from' key"))?;
    let to = message_dict
        .get("to")
        .map(|value| value.to_string())
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'to' key"))?;
    let email_to_list: Vec<String> =
        odoo_tools::mail::email_split(&to).into_iter().map(|email| email.to_lowercase()).collect();
    let email_to_localparts: Vec<String> = email_to_list
        .iter()
        .filter_map(|email| filter_excluded_local_part(email))
        .filter(|local| !local.is_empty())
        .collect();
    // Delivered-To is a safe bet in most modern MTAs, but we have to fallback on To + Cc values
    // for all the odd MTAs out there, as there is no standard header for the envelope's `rcpt_to` value.
    let recipients = message_dict
        .get("recipients")
        .map(|value| value.to_string())
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'recipients' key"))?;
    let recipients_cc = message_dict
        .get("recipients_cc")
        .map(|value| value.to_string())
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'recipients_cc' key"))?;
    let mut rcpt_tos_list: Vec<String> = odoo_tools::mail::email_split(&recipients)
        .into_iter()
        .map(|email| email.to_lowercase())
        .collect();
    rcpt_tos_list.extend(odoo_tools::mail::email_split(&recipients_cc).into_iter().map(|email| email.to_lowercase()));
    let rcpt_tos_localparts: Vec<String> = rcpt_tos_list
        .iter()
        .filter_map(|email| filter_excluded_local_part(email))
        .filter(|local| !local.is_empty())
        .collect();
    let mut rcpt_tos_valid_list = rcpt_tos_list.clone();

    // 1. Handle reply
    //    if destination = alias with different model -> consider it is a forward and not a reply
    //    if destination = alias with same model -> check contact settings as they still apply
    if let (Some(reply_model_name), Some(reply_thread)) = (&reply_model, reply_thread_id) {
        let reply_model_id = ret_value(
            recs.env().model("ir.model").call("_get_id", &[v!(reply_model_name.as_str())], &Object::new()).await?,
            "ir.model._get_id",
        )?;
        let other_model_aliases = recs.env().model("mail.alias").search(
            &v!([
                v!("&"),
                v!(["alias_model_id", "!=", reply_model_id]),
                v!("|"),
                v!(["alias_full_name", "in", email_to_list.iter().map(String::as_str).collect::<Vec<_>>()]),
                v!("&"),
                v!(["alias_name", "in", email_to_localparts.iter().map(String::as_str).collect::<Vec<_>>()]),
                v!(["alias_incoming_local", "=", true]),
            ]),
            0,
            None,
            None,
        )
        .await?;
        if !other_model_aliases.is_empty() {
            is_a_reply = false;
            reply_model = None;
            reply_thread_id = None;
            let full_names: Vec<String> = other_model_aliases
                .mapped("alias_full_name")
                .await?
                .into_iter()
                .map(|value| value.to_string())
                .collect();
            let local_names: Vec<String> = other_model_aliases
                .filtered_field("alias_incoming_local")
                .await?
                .mapped("alias_name")
                .await?
                .into_iter()
                .map(|value| value.to_string())
                .collect();
            rcpt_tos_valid_list.retain(|to| {
                full_names.iter().any(|name| name == to)
                    || to.split_once('@').map(|(left, _)| left).is_some_and(|local| {
                        local_names.iter().any(|name| name == local)
                    })
            });
        }
        let _ = reply_thread;
    }
    let rcpt_tos_valid_localparts: Vec<String> = rcpt_tos_valid_list
        .iter()
        .filter_map(|email| filter_excluded_local_part(email))
        .filter(|local| !local.is_empty())
        .collect();

    if is_a_reply && reply_model.is_some() {
        let reply_model_name = reply_model.clone().unwrap();
        let reply_model_id = ret_value(
            recs.env().model("ir.model").call("_get_id", &[v!(reply_model_name.as_str())], &Object::new()).await?,
            "ir.model._get_id",
        )?;
        let dest_aliases = recs.env().model("mail.alias").search(
            &v!([
                v!("&"),
                v!(["alias_model_id", "=", reply_model_id]),
                v!("|"),
                v!(["alias_full_name", "in", rcpt_tos_list.iter().map(String::as_str).collect::<Vec<_>>()]),
                v!("&"),
                v!(["alias_name", "in", rcpt_tos_localparts.iter().map(String::as_str).collect::<Vec<_>>()]),
                v!(["alias_incoming_local", "=", true]),
            ]),
            0,
            Some(1),
            None,
        )
        .await?;
        let found_user = recs
            .call(
                "_mail_find_user_for_gateway",
                &[v!(email_from.as_str())],
                &vals! {"alias": Value::from_vec(dest_aliases.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect::<Vec<_>>())},
            )
            .await?;
        let user_id = gateway_user_id(&recs, found_user).await?;
        let route = Route {
            model: reply_model_name,
            thread_id: reply_thread_id,
            custom_values: None,
            user_id: Some(user_id),
            alias_id: dest_aliases.ids().first().and_then(|id| id.as_i64()),
        };
        match routing_check_route_impl(recs, message, message_dict, &route, false).await? {
            RouteCheck::Route(route) => {
                log_info(format!(
                    "Routing mail from {} to {} with Message-Id {}: direct reply to msg: model: {}, thread_id: {}, custom_values: {}, uid: {}",
                    email_from, to, message_id, route.model, route.thread_id.map_or(Value::Bool(false), Value::Int).py_repr(), Value::Null.py_repr(), recs.env().uid(),
                ));
                return Ok(vec![route]);
            }
            RouteCheck::Invalid => return Ok(Vec::new()),
            RouteCheck::Skipped => {}
        }
    }

    // 2. Handle new incoming email by checking aliases and applying their settings
    // prefetch catchall aliases as they are used several times
    let all_aliases = recs.env().model("mail.alias.domain").search(&v!([]), 0, None, None).await?;
    let catchall_emails = all_aliases.mapped("catchall_email").await?;
    let recs = recs.with_context(vals! {"mail_catchall_aliases": catchall_emails});
    if !rcpt_tos_list.is_empty() {
        // no route found for a matching reference (or reply), so parent is invalid
        message_dict.shift_remove("parent_id");

        // check it does not directly contact catchall
        if detect_write_to_catchall_impl(&recs, message_dict).await? {
            log_info(format!(
                "Routing mail from {} to {} with Message-Id {}: direct write to catchall, bounce",
                email_from, to, message_id
            ));

            // TODO master: merge the logic with _detect_write_to_catchall.
            let mut recipient_company = recs.env().company().await?;
            let email_to_list: Vec<String> = odoo_tools::mail::email_split(&to)
                .into_iter()
                .map(|email| odoo_tools::mail::email_normalize(&email, true).unwrap_or(email))
                .collect();
            for alias in all_aliases.iter() {
                let catchall_email = alias.get("catchall_email").await?;
                let company_ids = alias.recs("company_ids").await?;
                let in_to = catchall_email
                    .as_str()
                    .is_some_and(|catchall| !catchall.is_empty() && email_to_list.iter().any(|to| to == catchall));
                if in_to && !company_ids.is_empty() && !company_ids.contains(&recipient_company)? {
                    recipient_company = company_ids.at(0)?;
                }
            }

            let body = ret_value(
                recs.env()
                    .model("ir.qweb")
                    .call(
                        "_render",
                        &[v!("mail.mail_bounce_catchall"), vals! {
                            "message": message.clone(),
                            "res_company": Value::from_vec(recipient_company.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect::<Vec<_>>()),
                        }.into()],
                        &Object::new(),
                    )
                    .await?,
                "ir.qweb._render",
            )?;
            let bounce_recs = recs.with_company(&recipient_company).await?;
            let reply_to = recipient_company.get("email").await?;
            bounce_recs
                .call(
                    "_routing_create_bounce_email",
                    &[v!(email_from.as_str()), body, message.clone()],
                    &vals! {
                        "references": format!("{message_id} {}", odoo_tools::mail::generate_tracking_message_id("loop-detection-bounce-email")),
                        "reply_to": reply_to,
                    },
                )
                .await?;
            return Ok(Vec::new());
        }

        let dest_aliases = recs.env().model("mail.alias").search(
            &v!([
                v!("|"),
                v!(["alias_full_name", "in", rcpt_tos_valid_list.iter().map(String::as_str).collect::<Vec<_>>()]),
                v!("&"),
                v!(["alias_name", "in", rcpt_tos_valid_localparts.iter().map(String::as_str).collect::<Vec<_>>()]),
                v!(["alias_incoming_local", "=", true]),
            ]),
            0,
            None,
            None,
        )
        .await?;
        if !dest_aliases.is_empty() {
            let mut routes: Vec<Route> = Vec::new();
            for alias in dest_aliases.iter() {
                let alias_model = alias
                    .sudo(true)
                    .recs("alias_model_id")
                    .await?
                    .get("model")
                    .await?
                    .to_string();
                let force_thread_id = alias.get("alias_force_thread_id").await?.as_i64();
                // `ast.literal_eval(alias.alias_defaults)`
                let alias_defaults = odoo_tools::safe_eval::const_eval(&alias.get("alias_defaults").await?.to_string())?;
                let custom_values = match alias_defaults {
                    Value::Object(values) => Some(values),
                    Value::Null | Value::Bool(false) => None,
                    other => {
                        return Err(OdooError::internal(format!(
                            "alias_defaults should be a dict, got {other:?}"
                        )))
                    }
                };
                let found_user = recs
                    .call(
                        "_mail_find_user_for_gateway",
                        &[v!(email_from.as_str())],
                        &vals! {"alias": Value::from_vec(alias.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect::<Vec<_>>())},
                    )
                    .await?;
                let user_id = gateway_user_id(&recs, found_user).await?;
                let route = Route {
                    model: alias_model,
                    thread_id: force_thread_id,
                    custom_values,
                    user_id: Some(user_id),
                    alias_id: alias.id().ok().and_then(|id| id.as_i64()),
                };
                // `AliasModel = self.env[route[0]] if route[0] in self.env and
                // hasattr(self.env[route[0]], '_routing_check_route') else self`
                let alias_model_recs = if recs.env().contains_model(&route.model)
                    && has_method(&recs.env().model(&route.model), "_routing_check_route")
                {
                    recs.env().model(&route.model)
                } else {
                    recs.clone()
                };
                match routing_check_route_impl(&alias_model_recs, message, message_dict, &route, true).await? {
                    RouteCheck::Route(route) => {
                        log_info(format!(
                            "Routing mail from {} to {} with Message-Id {}: direct alias match: {}",
                            email_from, to, message_id, route.to_value().py_repr(),
                        ));
                        routes.push(route);
                    }
                    RouteCheck::Skipped | RouteCheck::Invalid => {}
                }
            }
            return Ok(routes);
        }
    }

    // 3. Fallback to the provided parameters, if they work
    if let Some(fallback_model) = fallback_model {
        // no route found for a matching reference (or reply), so parent is invalid
        message_dict.shift_remove("parent_id");
        let found_user = recs.call("_mail_find_user_for_gateway", &[v!(email_from.as_str())], &Object::new()).await?;
        let user_id = gateway_user_id(&recs, found_user).await?;
        let route = Route {
            model: fallback_model.clone(),
            thread_id,
            custom_values,
            user_id: Some(user_id),
            alias_id: None,
        };
        match routing_check_route_impl(&recs, message, message_dict, &route, true).await? {
            RouteCheck::Route(route) => {
                log_info(format!(
                    "Routing mail from {} to {} with Message-Id {}: fallback to model:{}, thread_id:{}, custom_values:{}, uid:{}",
                    email_from, to, message_id, route.model, route.thread_id.map_or(Value::Bool(false), Value::Int).py_repr(),
                    route.custom_values.as_ref().map(|values| Value::Object(values.clone()).py_repr()).unwrap_or_else(|| Value::Null.py_repr()), route.user_id.map_or(Value::Bool(false), Value::Int).py_repr(),
                ));
                return Ok(vec![route]);
            }
            _ => {}
        }
    }

    // 4. Recipients contain catchall and unroutable emails -> bounce
    if !rcpt_tos_list.is_empty() {
        let recs = recs.with_context(vals! {"mail_catchall_write_any_to": v!(true)});
        if detect_write_to_catchall_impl(&recs, message_dict).await? {
            log_info(format!(
                "Routing mail from {} to {} with Message-Id {}: write to catchall + other unroutable emails, bounce",
                email_from, to, message_id
            ));
            let body = ret_value(
                recs.env()
                    .model("ir.qweb")
                    .call("_render", &[v!("mail.mail_bounce_catchall"), vals! {"message": message.clone()}.into()], &Object::new())
                    .await?,
                "ir.qweb._render",
            )?;
            let reply_to = recs.env().company().await?.get("email").await?;
            recs
                .call(
                    "_routing_create_bounce_email",
                    &[v!(email_from.as_str()), body, message.clone()],
                    &vals! {
                        "references": format!("{message_id} {}", odoo_tools::mail::generate_tracking_message_id("loop-detection-bounce-email")),
                        "reply_to": reply_to,
                    },
                )
                .await?;
            return Ok(Vec::new());
        }
    }

    // ValueError if no routes found and if no bounce occurred
    Err(OdooError::internal(format!(
        "No possible route found for incoming message from {} to {} (Message-Id {}:). Create an appropriate mail.alias or force the destination model.",
        email_from, to, message_id
    )))
}

method! {
    /// `_message_route_process(self, message, message_dict, routes)` (mail_thread.py:1396).
    pub async fn _message_route_process(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        let routes_value: Value = p.get("routes", Value::Null)?;
        p.done()?;
        let mut message_dict = Object::from_value(&message_dict_value)?;
        let routes = routes_of_value(&routes_value)?;
        let thread = message_route_process_impl(recs, &message, &mut message_dict, &routes).await?;
        Ok(Ret::Records(thread))
    }
}

/// The body of [`_message_route_process`], shared with `message_process`.
pub(super) async fn message_route_process_impl(
    recs: &Records,
    message: &Value,
    message_dict: &mut Object,
    routes: &[Route],
) -> OdooResult<Records> {
    // `self = self.with_context(attachments_mime_plainxml=True)` — import XML attachments as text
    let recs = recs.with_context(vals! {"attachments_mime_plainxml": v!(true)});
    // postpone setting message_dict.partner_ids after message_post, to avoid double notifications
    let original_partner_ids =
        message_dict
            .shift_remove("partner_ids")
            .unwrap_or_else(|| Value::from_vec(Vec::<Value>::new()));
    let original_partner_cc_ids =
        message_dict
            .shift_remove("partner_cc_ids")
            .unwrap_or_else(|| Value::from_vec(Vec::<Value>::new()));
    let mut thread = recs.browse(());
    for route in routes {
        let mut subtype_id = Value::Bool(false);
        let related_user = recs
            .env()
            .model("res.users")
            .browse(route.user_id.map(Id::Db).into_iter().collect::<Vec<_>>());
        let model = recs
            .env()
            .model(&route.model)
            .with_context(vals! {"mail_create_nosubscribe": v!(true), "mail_create_nolog": v!(true)});
        if !(route.thread_id.is_some() && has_method(&model, "message_update"))
            && !has_method(&model, "message_new")
        {
            return Err(OdooError::internal(format!(
                "Undeliverable mail with Message-Id {}, model {} does not accept incoming emails",
                message_dict.get("message_id").map(|value| value.to_string()).unwrap_or_default(),
                route.model,
            )));
        }

        // disabled subscriptions during message_new/update to avoid having the system user running the
        // email gateway become a follower of all inbound messages
        let mut model_ctx = model.clone();
        if route.alias_id.is_some() {
            if recs.env().is_system().await? {
                model_ctx = model_ctx.with_user(related_user.int_ids()?.first().copied().unwrap_or(0));
            }
            model_ctx = model_ctx.sudo(true);
        }
        if route.thread_id.is_some() && has_method(&model_ctx, "message_update") {
            thread = model_ctx.browse(Id::Db(route.thread_id.unwrap()));
            // for domain, operation in thread._mail_get_operation_for_mail_message_operation('create')
            let operations = ret_value(
                thread
                    .call("_mail_get_operation_for_mail_message_operation", &[v!("create")], &Object::new())
                    .await?,
                "_mail_get_operation_for_mail_message_operation",
            )?;
            let mut allowed = false;
            for pair in operations.as_slice().unwrap_or_default() {
                let Some(items) = pair.as_slice() else {
                    return Err(OdooError::internal(
                        "_mail_get_operation_for_mail_message_operation should give (domain, operation) pairs",
                    ));
                };
                let operation = items.get(1).map(|value| value.to_string()).unwrap_or_default();
                let domain = Domain::new(items.first().unwrap_or(&Value::Bool(false)))?;
                if !thread.sudo(true).filtered_domain(&domain).await?.is_empty() {
                    thread.check_access(&operation).await?;
                    allowed = true;
                    break;
                }
            }
            if !allowed {
                return Err(OdooError::access("You cannot post on this record."));
            }
            thread.call("message_update", &[Value::Object(message_dict.clone())], &Object::new()).await?;
        } else {
            // if a new thread is created, parent is irrelevant
            message_dict.shift_remove("parent_id");
            // Report failure/record success of message creation except if alias is not defined (fallback model case)
            let custom_values = route
                .custom_values
                .clone()
                .map(Value::Object)
                .unwrap_or(Value::Null);
            let new_thread = model_ctx
                .call("message_new", &[Value::Object(message_dict.clone()), custom_values], &Object::new())
                .await;
            match new_thread {
                Ok(new_thread) => {
                    thread = match new_thread {
                        Ret::Records(records) => records,
                        Ret::Value(value) => recs.env().model(&route.model).browse(
                            db_ids_of_value(&value).into_iter().map(Id::Db).collect::<Vec<_>>(),
                        ),
                        Ret::None => thread.clone(),
                    };
                    if let Some(alias_id) = route.alias_id {
                        let alias = recs.env().model("mail.alias").browse(Id::Db(alias_id));
                        if alias.get("alias_status").await?.to_string() != "valid" {
                            alias.set("alias_status", "valid").await?;
                        }
                    }
                }
                Err(err) => {
                    if let Some(alias_id) = route.alias_id {
                        // `with self.pool.cursor() as new_cr:` — a fresh cursor of
                        // the registry, committed on a clean exit like the Python
                        // context manager does
                        let new_cr = recs.env().registry().cursor(false).await?;
                        let new_env = odoo_orm::environments::Environment::new(
                            new_cr,
                            recs.env().uid(),
                            recs.env().context().clone(),
                            recs.env().su(),
                            recs.env().registry().clone(),
                        )?;
                        new_env
                            .model("mail.alias")
                            .browse(Id::Db(alias_id))
                            .call(
                                "_alias_bounce_incoming_email",
                                &[message.clone(), Value::Object(message_dict.clone())],
                                &vals! {"set_invalid": v!(true)},
                            )
                            .await?;
                        new_env.cr().commit().await?;
                    }
                    return Err(err);
                }
            }
            let subtype = match thread.call("_creation_subtype", &[], &Object::new()).await? {
                Ret::Records(subtype) => subtype,
                _ => return Err(OdooError::internal("_creation_subtype did not return records")),
            };
            if !subtype.is_empty() {
                subtype_id = Value::Int(db_id(&subtype.id()?)?);
            }
        }

        // switch to odoobot for all incoming message creation
        // to have a high-privilege archived user so real_author_id is correctly computed
        let thread_root_id = recs
            .env()
            .ref_("base.user_root", true).await?
            .ok_or_else(|| OdooError::internal("base.user_root was not found"))?;
        let thread_root = thread.with_user(thread_root_id.int_ids()?.first().copied().unwrap_or(0));
        // replies to internal message are considered as notes, otherwise they are comments
        let mut parent_message = recs.env().model("mail.message");
        if message_dict.get("parent_id").is_some_and(Value::is_truthy) {
            parent_message = recs.env().model("mail.message").sudo(true).browse(Id::Db(
                message_dict.get("parent_id").and_then(Value::as_i64).unwrap_or(0),
            ));
        }
        let mut partner_ids: Vec<Value> = Vec::new();
        if !subtype_id.is_truthy() {
            let xmlid = if message_dict.get("is_internal").is_some_and(Value::is_truthy) {
                "mail.mt_note"
            } else {
                "mail.mt_comment"
            };
            subtype_id = ret_value(
                recs.env().model("ir.model.data").call("_xmlid_to_res_id", &[v!(xmlid)], &Object::new()).await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
        }
        // additional recipients
        // - internal: ping parent message author to ensure they are notified of a private answer
        // - from a customer: ping parent message author to be sure he is notified (will be removed
        //   if already follower or notified through incoming_email_to/cc)
        let parent_author = parent_message.recs("author_id").await?;
        if !parent_message.is_empty() && parent_author.len() == 1 {
            if message_dict.get("is_internal").is_some_and(Value::is_truthy) {
                partner_ids = vec![Value::Int(db_id(&parent_author.id()?)?)];
            } else if parent_author.get("partner_share").await?.is_truthy() {
                partner_ids = vec![Value::Int(db_id(&parent_author.id()?)?)];
            }
        }

        let incoming_email_cc =
            message_dict.shift_remove("cc_filtered").unwrap_or_else(|| v!(false));
        let incoming_email_to =
            message_dict.shift_remove("to_filtered").unwrap_or_else(|| v!(false));
        let mut post_params = message_dict.clone();
        post_params.insert("incoming_email_cc".to_string(), incoming_email_cc);
        post_params.insert("incoming_email_to".to_string(), incoming_email_to);
        post_params.insert("subtype_id".to_string(), subtype_id.clone());
        post_params.insert("partner_ids".to_string(), Value::from_vec(partner_ids));
        // remove computational values not stored on mail.message and avoid warnings when creating it
        for key in [
            "from",
            "recipients",
            "recipients_cc",
            "cc",
            "to", // use cc_filtered, to_filtered
            "references",
            "in_reply_to",
            "x_odoo_message_id",
            "is_bounce",
            "bounced_email",
            "bounced_message",
            "bounced_msg_ids",
            "bounced_partner",
        ] {
            post_params.shift_remove(key);
        }
        let new_msg = if thread_root.model_name() == "mail.thread" {
            // message with parent_id not linked to record
            match thread_root.call("message_notify", &[], &post_params).await? {
                Ret::Records(records) => Some(records),
                Ret::Value(value) => {
                    let ids = db_ids_of_value(&value).into_iter().map(Id::Db).collect::<Vec<_>>();
                    if ids.is_empty() {
                        None
                    } else {
                        Some(recs.env().model("mail.message").browse(ids))
                    }
                }
                Ret::None => None,
            }
        } else {
            // if no author, skip any author subscribe check; otherwise message_post
            // checks anyway for real author and filters inactive (like odoobot)
            let thread_root = thread_root.with_context(vals! {
                "mail_post_autofollow_author_skip": !message_dict.get("author_id").is_some_and(Value::is_truthy),
            });
            match thread_root.call("message_post", &[], &post_params).await? {
                Ret::Records(records) => Some(records),
                Ret::Value(value) => {
                    let ids = db_ids_of_value(&value).into_iter().map(Id::Db).collect::<Vec<_>>();
                    if ids.is_empty() {
                        None
                    } else {
                        Some(recs.env().model("mail.message").browse(ids))
                    }
                }
                Ret::None => None,
            }
        };

        if let Some(new_msg) = new_msg {
            if original_partner_ids.is_truthy() || original_partner_cc_ids.is_truthy() {
                // postponed after message_post, because this is an external message and we don't want to create
                // duplicate emails due to notifications
                let mut update_vals = Object::new();
                if original_partner_ids.is_truthy() {
                    update_vals.insert("partner_ids".to_string(), original_partner_ids.clone());
                }
                if original_partner_cc_ids.is_truthy() {
                    update_vals.insert("partner_cc_ids".to_string(), original_partner_cc_ids.clone());
                }
                new_msg.write(update_vals).await?;
            }
        }
    }
    // Python returns `thread.with_env(self.env)` — the thread is already on
    // this environment.
    Ok(thread)
}

method! {
    /// `message_process(self, model, message, custom_values=None,
    /// save_original=False, strip_attachments=False, thread_id=None)` (mail_thread.py:1503):
    /// process an incoming RFC2822 email message, relying on
    /// ``mail.message.parse()`` for the parsing operation, and
    /// ``message_route()`` to figure out the target model.
    ///
    /// Once the target model is known, its ``message_new`` method is called
    /// with the new message (if the thread record did not exist) or its
    /// ``message_update`` method (if it did).
    ///
    /// :param model: the fallback model to use if the message does not match any
    ///     of the currently configured mail aliases (may be None if a matching
    ///     alias is supposed to be present)
    /// :param message: source of the RFC2822 message
    /// :param custom_values: optional dictionary of field values to pass to
    ///     ``message_new`` if a new record needs to be created. Ignored if the
    ///     thread record already exists, and also if a matching mail.alias was
    ///     found (aliases define their own defaults)
    /// :param save_original: whether to keep a copy of the original email source
    ///     attached to the message after it is imported.
    /// :param strip_attachments: whether to strip all attachments before
    ///     processing the message, in order to save some space.
    /// :param thread_id: optional ID of the record/thread from ``model`` to
    ///     which this mail should be attached. When provided, this overrides the
    ///     automatic detection based on the message headers.
    pub async fn message_process(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: Option<String> = p.opt("model")?;
        let message: Value = p.get("message", Value::Null)?;
        let custom_values: Option<Object> = p.opt("custom_values")?;
        let save_original: bool = p.get("save_original", false)?;
        let strip_attachments: bool = p.get("strip_attachments", false)?;
        let thread_id: Option<i64> = p.opt("thread_id")?;
        p.done()?;
        message_process_impl(recs, model, &message, custom_values, save_original, strip_attachments, thread_id).await
    }
}

/// The body of [`message_process`].
pub(super) async fn message_process_impl(
    recs: &Records,
    model: Option<String>,
    message: &Value,
    custom_values: Option<Object>,
    save_original: bool,
    strip_attachments: bool,
    thread_id: Option<i64>,
) -> OdooResult<Ret> {
    // extract message bytes - Python converts str/Binary values to bytes and
    // calls `email.message_from_bytes`; the port hands the raw value to
    // `message_parse`, which owns the parsing (unit mail-mdl-mail_thread_3).
    let mut msg_dict_value = ret_value(
        recs.call("message_parse", &[message.clone()], &vals! {"save_original": save_original}).await?,
        "message_parse",
    )?;
    let mut msg_dict = Object::from_value(&mut msg_dict_value)?;
    if strip_attachments {
        msg_dict.shift_remove("attachments");
    }

    let msg_id = msg_dict.get("message_id").cloned().unwrap_or(Value::Bool(false));
    let mut is_duplicate = recs
        .env()
        .model("mail.message")
        .search_count(&v!([v!(["message_id", "=", msg_id.clone()])]), Some(1))
        .await?
        != 0;
    if !is_duplicate && msg_id.is_truthy() {
        // Synchronize concurrent transactions for the same message_id to make the duplicate check reliable.
        // Use pg_try_advisory_xact_lock: if another transaction is already processing the same message_id,
        // treat it as a duplicate.
        let sql = odoo_tools::sql::SQL::format(
            "SELECT pg_try_advisory_xact_lock(hashtext(%s))",
            [odoo_tools::sql::SqlArg::Value(msg_id.clone())],
        )?;
        let row = recs.env().cr().fetchone_sql(&sql).await?;
        is_duplicate = !row.and_then(|row| row.first().cloned()).is_some_and(|value| value.is_truthy());
    }

    if is_duplicate {
        log_info(format!(
            "Ignored mail from {} to {} with Message-Id {}: found duplicated Message-Id during processing",
            msg_dict.get("email_from").map(|value| value.to_string()).unwrap_or_default(),
            msg_dict.get("to").map(|value| value.to_string()).unwrap_or_default(),
            msg_id.to_string(),
        ));
        return Ok(Ret::Value(v!(false)));
    }

    if detect_loop_headers_impl(&msg_dict)? {
        log_info(format!(
            "Ignored mail from {} to {} with Message-Id {}: reply to a bounce notification detected by headers",
            msg_dict.get("email_from").map(|value| value.to_string()).unwrap_or_default(),
            msg_dict.get("to").map(|value| value.to_string()).unwrap_or_default(),
            msg_dict.get("message_id").map(|value| value.to_string()).unwrap_or_default(),
        ));
        return Ok(Ret::None);
    }

    // find possible routes for the message; note this also updates notably
    // 'author_id' of msg_dict
    let routes =
        message_route_impl(recs, message, &mut msg_dict, model, thread_id, custom_values).await?;
    if detect_loop_sender_impl(recs, message, &msg_dict, &routes).await? {
        return Ok(Ret::None);
    }

    // update document-dependant values
    let post_process = ret_value(
        recs
            .call(
                "_message_parse_post_process",
                &[message.clone(), Value::Object(msg_dict.clone()), routes_to_value(&routes)],
                &Object::new(),
            )
            .await?,
        "_message_parse_post_process",
    )?;
    for (key, value) in Object::from_value(&post_process)? {
        msg_dict.insert(key, value);
    }

    // process routes
    let thread = message_route_process_impl(recs, message, &mut msg_dict, &routes).await?;
    Ok(Ret::Records(thread))
}
