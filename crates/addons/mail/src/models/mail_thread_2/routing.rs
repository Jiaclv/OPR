//! The mail gateway routing and loop detection of `mail.thread`
//! (`mail_thread.py:797-1170`): bounce handling, route checking and the
//! `_detect_*` guards. The email message crosses the `Value` boundary as raw
//! RFC 2822 bytes (the ported `ir.mail_server` convention); the recordsets
//! that Python puts inside `message_dict` (`bounced_message`,
//! `bounced_partner`) cross as ids.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{
    db_ids_of_value, extends_mail_thread, has_method, message_content_type_of, message_headers_of,
    ret_value, Route, RouteCheck,
};

/// `_logger = logging.getLogger(__name__)` (mail_thread.py:67), through the
/// `log` crate.
fn log_info(message: impl std::fmt::Display) {
    log::info!(target: "odoo.addons.mail.models.mail_thread", "{message}");
}

method! {
    /// `_routing_warn(self, error_message, message_id, route, raise_exception=True)`
    /// (mail_thread.py:797): tools method used in _routing_check_route: whether
    /// to log a warning or raise an error.
    pub async fn _routing_warn(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let error_message: String = p.get("error_message", String::new())?;
        let message_id: String = p.get("message_id", String::new())?;
        let route_value: Value = p.get("route", Value::Null)?;
        let raise_exception: bool = p.get("raise_exception", true)?;
        p.done()?;
        let route = Route::of_value(&route_value)?;
        routing_warn_impl(&error_message, &message_id, &route, raise_exception).await?;
        Ok(Ret::None)
    }
}

/// The body of [`_routing_warn`], shared with the typed route checking.
pub(super) async fn routing_warn_impl(
    error_message: &str,
    message_id: &str,
    route: &Route,
    raise_exception: bool,
) -> OdooResult<()> {
    let short_message = format!("Mailbox unavailable - {error_message}");
    let full_message = format!(
        "Routing mail with Message-Id {message_id}: route {}: {error_message}",
        route.to_value().py_repr(),
    );
    log_info(full_message);
    if raise_exception {
        // sender should not see private diagnostics info, just the error
        return Err(OdooError::internal(short_message)); // Python ValueError
    }
    Ok(())
}

method! {
    /// `_routing_create_bounce_email(self, email_from, body_html, message,
    /// **mail_values)` (mail_thread.py:807).
    pub async fn _routing_create_bounce_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_from: String = p.get("email_from", String::new())?;
        let body_html: String = p.get("body_html", String::new())?;
        let message: Value = p.get("message", Value::Null)?;
        let (remaining_args, mut mail_values) = p.remaining();
        let _ = remaining_args;
        p.done()?;
        routing_create_bounce_email_impl(recs, &email_from, &body_html, &message, &mut mail_values).await?;
        Ok(Ret::None)
    }
}

/// The body of [`_routing_create_bounce_email`], shared with the loop
/// detection.
pub(super) async fn routing_create_bounce_email_impl(
    recs: &Records,
    email_from: &str,
    body_html: &str,
    message: &Value,
    mail_values: &mut Object,
) -> OdooResult<()> {
    let headers = message_headers_of(message)?;
    let bounce_to = if headers.return_path.is_empty() { email_from.to_string() } else { headers.return_path };
    let mut bounce_mail_values = vals! {
        "author_id": false,
        "body_html": body_html,
        "subject": format!("Re: {}", headers.subject),
        "email_to": bounce_to,
        "auto_delete": true,
    };

    // find an email_from for the bounce email
    let mut email_from = String::new();
    let bounce_from = recs.env().company().await?.get("bounce_email").await?;
    let bounce_from = bounce_from.as_str().filter(|from| !from.is_empty()).map(str::to_string);
    if let Some(bounce_from) = bounce_from {
        email_from = odoo_tools::mail::formataddr(("MAILER-DAEMON", &bounce_from), "utf-8")?;
    }
    if email_from.is_empty() {
        let catchall_aliases = recs
            .env()
            .model("mail.alias.domain")
            .search(&v!([]), 0, None, None)
            .await?
            .mapped("catchall_email")
            .await?;
        // `any(catchall_email in message['To'] for catchall_email in catchall_aliases)`
        let any_catchall_in_to = catchall_aliases.iter().any(|alias| {
            alias
                .as_str()
                .is_some_and(|alias| !alias.is_empty() && headers.to.contains(alias))
        });
        if !any_catchall_in_to {
            email_from = headers.to.clone();
        }
    }
    if email_from.is_empty() {
        let user_email = recs.env().user().get("email_normalized").await?.to_string();
        email_from = odoo_tools::mail::formataddr(("MAILER-DAEMON", &user_email), "utf-8")?;
    }

    bounce_mail_values.insert("email_from".to_string(), v!(email_from));
    for (key, value) in std::mem::take(mail_values) {
        bounce_mail_values.insert(key, value);
    }
    let bounce_mail = recs.env().model("mail.mail").sudo(true).create(vec![bounce_mail_values]).await?;
    bounce_mail.call("send", &[], &Object::new()).await?;
    Ok(())
}

method! {
    /// `_routing_handle_bounce(self, email_message, message_dict)` (mail_thread.py:833):
    /// handle bounce of incoming email. Based on values of the bounce (email
    /// and related partner, send message and its messageID)
    ///
    ///   * find blacklist-enabled records with email_normalized = bounced email
    ///     and call ``_message_receive_bounce`` on each of them to propagate
    ///     bounce information through various records linked to same email;
    ///   * if not already done (i.e. if original record is not blacklist enabled
    ///     like a bounce on an applicant), find record linked to bounced message
    ///     and call ``_message_receive_bounce``;
    ///
    /// :param email_message: incoming email;
    /// :type email_message: email.message;
    /// :param message_dict: dictionary holding already-parsed values and in
    ///     which bounce-related values will be added;
    /// :type message_dict: dictionary;
    pub async fn _routing_handle_bounce(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_message: Value = p.get("email_message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        p.done()?;
        let mut message_dict = Object::from_value(&message_dict_value)?;
        routing_handle_bounce_impl(recs, &email_message, &mut message_dict).await?;
        Ok(Ret::None)
    }
}

/// The body of [`_routing_handle_bounce`], shared with `message_route` (which
/// keeps the mutations of `message_dict`).
pub(super) async fn routing_handle_bounce_impl(
    recs: &Records,
    message: &Value,
    message_dict: &mut Object,
) -> OdooResult<()> {
    let _ = message;
    let mut bounced_record: Option<Records> = None;
    let mut bounced_record_done = false;
    let required = |key: &str| {
        message_dict
            .get(key)
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("message_dict is missing the {key:?} key")))
    };
    let bounced_email = required("bounced_email")?;
    let bounced_partner = required("bounced_partner")?; // ids: a recordset in Python
    let bounced_msg_ids = required("bounced_msg_ids")?;
    let bounced_message_ids = required("bounced_message")?; // ids: a recordset in Python
    let mut bounced_model = String::new();
    let mut bounced_res_id: Option<i64> = None;

    if bounced_email.is_truthy() {
        let bounced_msg = recs.env().model("mail.message").browse(
            db_ids_of_value(&bounced_message_ids).into_iter().map(Id::Db).collect::<Vec<_>>(),
        );
        let bounced_model_value = bounced_msg.get("model").await?;
        bounced_res_id = bounced_msg.get("res_id").await?.as_i64();
        bounced_model = bounced_model_value.to_string();

        if bounced_model_value.is_truthy()
            && recs.env().contains_model(&bounced_model)
            && bounced_res_id.is_some()
        {
            bounced_record = Some(
                recs.env()
                    .model(&bounced_model)
                    .sudo(true)
                    .browse(Id::Db(bounced_res_id.unwrap()))
                    .exists()
                    .await?,
            );
        }

        let bl_models = recs.env().model("ir.model").sudo(true).search(
            &v!(["&", v!(["is_mail_blacklist", "=", true]), v!(["model", "!=", "mail.thread.blacklist"])]),
            0,
            None,
            None,
        )
        .await?;
        for bl_model in bl_models.iter() {
            let model = bl_model.get("model").await?.to_string();
            if !recs.env().contains_model(&model) {
                continue; // transient test mode
            }
            let rec_bounce_w_email = recs
                .env()
                .model(&model)
                .sudo(true)
                .search(&v!([v!(["email_normalized", "=", bounced_email.as_str().unwrap_or_default()])]), 0, None, None)
                .await?;
            rec_bounce_w_email
                .call(
                    "_message_receive_bounce",
                    &[bounced_email.clone(), bounced_partner.clone()],
                    &Object::new(),
                )
                .await?;
            bounced_record_done = bounced_record_done
                || bounced_record.as_ref().is_some_and(|record| {
                    model == bounced_model && rec_bounce_w_email.contains(record).unwrap_or(false)
                });
        }

        // set record as bounced unless already done due to blacklist mixin
        if bounced_record.is_some()
            && !bounced_record_done
            && extends_mail_thread(bounced_record.as_ref().unwrap())
        {
            bounced_record
                .as_ref()
                .unwrap()
                .call(
                    "_message_receive_bounce",
                    &[bounced_email.clone(), bounced_partner.clone()],
                    &Object::new(),
                )
                .await?;
        }

    if !bounced_msg.is_empty() && (bounced_email.is_truthy() || bounced_partner.is_truthy()) {
        let bounced_message_id = bounced_msg.id().ok();
        let domain = Domain::condition(
            "mail_message_id",
            "=",
            bounced_message_id.map_or(Value::Bool(false), |id| id.to_value()),
        );
        let mut sub_domains = Vec::new();
            if bounced_partner.is_truthy() {
                sub_domains.push(Domain::condition("res_partner_id", "in", bounced_partner.clone()));
            }
            if bounced_email.is_truthy() {
                sub_domains.push(Domain::condition("mail_email_address", "=", bounced_email.clone()));
            }
            let full_domain = domain.and_(Domain::or_all(sub_domains));
            let body = message_dict.get("body").map(Value::to_string).unwrap_or_default();
            recs.env()
                .model("mail.notification")
                .sudo(true)
                .search(&Value::from_vec(full_domain.iter_legacy()), 0, None, None)
                .await?
                .write(vals! {
                    "failure_reason": odoo_tools::mail::html2plaintext(Some(body.as_str()), None, false),
                    "failure_type": "mail_bounce",
                    "notification_status": "bounce",
                })
                .await?;
        }
    }

    let email_from = message_dict.get("email_from").map(Value::to_string).unwrap_or_default();
    let to = message_dict.get("to").map(Value::to_string).unwrap_or_default();
    let message_id = message_dict.get("message_id").map(Value::to_string).unwrap_or_default();
    if bounced_record.is_some() {
        log_info(format!(
            "Routing mail from {} to {} with Message-Id {}: not routing bounce email from {} replying to {} (model {} ID {})",
            email_from, to, message_id, bounced_email.py_repr(), bounced_msg_ids.py_repr(), bounced_model, bounced_res_id.map_or(Value::Bool(false), Value::Int).py_repr(),
        ));
    } else if bounced_email.is_truthy() {
        log_info(format!(
            "Routing mail from {} to {} with Message-Id {}: not routing bounce email from {} replying to {} (no document found)",
            email_from, to, message_id, bounced_email.py_repr(), bounced_msg_ids.py_repr(),
        ));
    } else {
        log_info(format!(
            "Routing mail from {} to {} with Message-Id {}: not routing bounce email.",
            email_from, to, message_id,
        ));
    }
    Ok(())
}

method! {
    /// `_routing_check_route(self, message, message_dict, route, raise_exception=True)`
    /// (mail_thread.py:894): verify route validity.
    pub async fn _routing_check_route(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        let route_value: Value = p.get("route", Value::Null)?;
        let raise_exception: bool = p.get("raise_exception", true)?;
        p.done()?;
        let mut message_dict = Object::from_value(&message_dict_value)?;
        let route = Route::of_value(&route_value)?;
        match routing_check_route_impl(recs, &message, &mut message_dict, &route, raise_exception).await? {
            RouteCheck::Route(route) => Ok(Ret::Value(route.to_value())),
            RouteCheck::Skipped => Ok(Ret::Value(v!([]))), // Python ()
            RouteCheck::Invalid => Ok(Ret::Value(v!(false))),
        }
    }
}

/// The body of [`_routing_check_route`], shared with `message_route` (which
/// keeps the mutations of `message_dict`).
pub(super) async fn routing_check_route_impl(
    recs: &Records,
    message: &Value,
    message_dict: &mut Object,
    route: &Route,
    raise_exception: bool,
) -> OdooResult<RouteCheck> {
    // Python asserts `isinstance(route, (list, tuple))` and `len(route) == 5`;
    // the typed [`Route`] carries both invariants.
    let required_str = |key: &str| -> OdooResult<String> {
        message_dict
            .get(key)
            .map(Value::to_string)
            .ok_or_else(|| OdooError::internal(format!("message_dict is missing the {key:?} key")))
    };
    let message_id = required_str("message_id")?;
    let email_from = required_str("email_from")?;
    let model = route.model.clone();
    let mut thread_id = route.thread_id;

    // Wrong model
    if model.is_empty() {
        routing_warn_impl("target model unspecified", &message_id, route, raise_exception).await?;
        return Ok(RouteCheck::Skipped);
    }
    if !recs.env().contains_model(&model) {
        routing_warn_impl(&format!("unknown target model {model}"), &message_id, route, raise_exception)
            .await?;
        return Ok(RouteCheck::Skipped);
    }
    let record_set = match thread_id {
        Some(thread_id) => recs.env().model(&model).browse(Id::Db(thread_id)),
        None => recs.env().model(&model),
    };

    // Existing Document: check if exists and model accepts the mailgateway; if not, fallback on create if allowed
    if let Some(original_thread_id) = thread_id {
        if record_set.exists().await?.is_empty() {
            routing_warn_impl(
                &format!("reply to missing document ({model},{original_thread_id}), fall back on document creation"),
                &message_id,
                route,
                false,
            )
            .await?;
            thread_id = None;
        } else if !has_method(&record_set, "message_update") {
            routing_warn_impl(
                &format!("reply to model {model} that does not accept document update, fall back on document creation"),
                &message_id,
                route,
                false,
            )
            .await?;
            thread_id = None;
        }
    }

    // New Document: check model accepts the mailgateway
    if thread_id.is_none() && !model.is_empty() && !has_method(&record_set, "message_new") {
        routing_warn_impl(&format!("model {model} does not accept document creation"), &message_id, route, raise_exception)
            .await?;
        return Ok(RouteCheck::Skipped);
    }

    // Alias: check alias_contact settings
    if let Some(alias_id) = route.alias_id {
        let alias = recs.env().model("mail.alias").browse(Id::Db(alias_id));
        // Update message author. We do it now because we need it for aliases contact
        // settings check. Not great to do it in middle of route processing but hey
        let author_missing = message_dict
            .get("author_id")
            .map(|author| !author.is_truthy())
            .unwrap_or(true);
        if author_missing {
            let mut link_doc = record_set.clone();
            let alias_parent_model = alias.recs("alias_parent_model_id").await?;
            let alias_parent_thread_id = alias.get("alias_parent_thread_id").await?.as_i64();
            if link_doc.is_empty()
                && alias_parent_model.len() == 1
                && alias_parent_thread_id.is_some()
            {
                link_doc = recs
                    .env()
                    .model(&alias_parent_model.get("model").await?.to_string())
                    .browse(Id::Db(alias_parent_thread_id.unwrap()));
            }
            // `link_doc if link_doc and hasattr(link_doc, '_partner_find_from_emails_single') else self.env['mail.thread']`
            let link_doc = if !link_doc.is_empty() && has_method(&link_doc, "_partner_find_from_emails_single") {
                link_doc
            } else {
                recs.env().model("mail.thread")
            };
            let authors = link_doc
                .call(
                    "_partner_find_from_emails_single",
                    &[v!([email_from.as_str()])],
                    &vals! {"no_create": v!(true)},
                )
                .await?;
            if let Ret::Records(authors) = authors {
                if !authors.is_empty() {
                    message_dict.insert(
                        "author_id".to_string(),
                        Value::Int(authors.int_ids()?.first().copied().unwrap_or(0)),
                    );
                }
            }
        }

        let obj = if thread_id.is_some() {
            record_set.at(0)?
        } else if alias.recs("alias_parent_model_id").await?.len() == 1
            && alias.get("alias_parent_thread_id").await?.as_i64().is_some()
        {
            recs.env()
                .model(&alias.recs("alias_parent_model_id").await?.get("model").await?.to_string())
                .browse(Id::Db(alias.get("alias_parent_thread_id").await?.as_i64().unwrap()))
        } else {
            recs.env().model(&model)
        };
        let error = ret_value(
            obj.call(
                "_alias_get_error",
                &[message.clone(), Value::Object(message_dict.clone()), v!(alias_id)],
                &Object::new(),
            )
            .await?,
            "_alias_get_error",
        )?;
        if error.is_truthy() {
            let error_message = match &error {
                Value::Object(error) => error
                    .get("message")
                    .map(Value::to_string)
                    .filter(|message| !message.is_empty())
                    .unwrap_or_else(|| "unknown error".to_string()),
                other => other.to_string(),
            };
            let is_config_error = matches!(&error, Value::Object(error) if error.get("is_config_error").is_some_and(Value::is_truthy));
            routing_warn_impl(
                &format!("alias {}: {error_message}", alias.get("alias_name").await?.to_string()),
                &message_id,
                route,
                false,
            )
            .await?;
            alias
                .call(
                    "_alias_bounce_incoming_email",
                    &[message.clone(), Value::Object(message_dict.clone())],
                    &vals! {"set_invalid": is_config_error},
                )
                .await?;
            return Ok(RouteCheck::Invalid);
        }
    }

    Ok(RouteCheck::Route(Route {
        model,
        thread_id,
        custom_values: route.custom_values.clone(),
        user_id: route.user_id,
        alias_id: route.alias_id,
    }))
}

method! {
    /// `_routing_reset_bounce(self, email_message, message_dict)` (mail_thread.py:995):
    /// called by ``message_process`` when a new mail is received from an email
    /// address. If the email is related to a partner, we consider that the
    /// number of message_bounce is not relevant anymore as the email is valid -
    /// as we received an email from this address. The model is here hardcoded
    /// because we cannot know with which model the incoming mail match. We
    /// consider that if a mail arrives, we have to clear bounce for each model
    /// having bounce count.
    pub async fn _routing_reset_bounce(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _email_message: Value = p.get("email_message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        p.done()?;
        let message_dict = Object::from_value(&message_dict_value)?;
        routing_reset_bounce_impl(recs, &message_dict).await?;
        Ok(Ret::None)
    }
}

/// The body of [`_routing_reset_bounce`], shared with `message_route`.
pub(super) async fn routing_reset_bounce_impl(recs: &Records, message_dict: &Object) -> OdooResult<()> {
    let email_from = message_dict
        .get("email_from")
        .map(Value::to_string)
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'email_from' key"))?;
    let Some(normalized_from) = odoo_tools::mail::email_normalize(&email_from, true) else {
        return Ok(());
    };
    let bl_models = recs.env().model("ir.model").sudo(true).search(
        &v!(["&", v!(["is_mail_blacklist", "=", true]), v!(["model", "!=", "mail.thread.blacklist"])]),
        0,
        None,
        None,
    )
    .await?;
    for bl_model in bl_models.iter() {
        let model = bl_model.get("model").await?.to_string();
        if !recs.env().contains_model(&model) {
            continue; // transient test mode
        }
        let bounced = recs
            .env()
            .model(&model)
            .sudo(true)
            .search(
                &v!([v!(["message_bounce", ">", 0]), v!(["email_normalized", "=", normalized_from.as_str()])]),
                0,
                None,
                None,
            )
            .await?;
        bounced.call("_message_reset_bounce", &[v!(normalized_from.as_str())], &Object::new()).await?;
    }
    Ok(())
}

method! {
    /// `_detect_is_bounce(self, message, message_dict)` (mail_thread.py:1010):
    /// return True if the given email is a bounce email.
    pub async fn _detect_is_bounce(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        p.done()?;
        let message_dict = Object::from_value(&message_dict_value)?;
        Ok(Ret::Value(detect_is_bounce_impl(recs, &message, &message_dict).await?.into()))
    }
}

/// The body of [`_detect_is_bounce`], shared with `message_route`.
pub(super) async fn detect_is_bounce_impl(
    recs: &Records,
    message: &Value,
    message_dict: &Object,
) -> OdooResult<bool> {
    // detection based on email_to
    let bounce_aliases = recs
        .env()
        .model("mail.alias.domain")
        .search(&v!([]), 0, None, None)
        .await?
        .mapped("bounce_email")
        .await?;
    let to = message_dict
        .get("to")
        .map(Value::to_string)
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'to' key"))?;
    let email_to_list: Vec<String> = odoo_tools::mail::email_split(&to)
        .into_iter()
        .map(|email| odoo_tools::mail::email_normalize(&email, true).unwrap_or(email))
        .collect();
    let aliases: Vec<String> = bounce_aliases.iter().map(Value::to_string).collect();
    if !aliases.is_empty() && email_to_list.iter().any(|email| aliases.contains(email)) {
        return Ok(true);
    }

    // detection based on email_from
    let email_from = message_dict
        .get("email_from")
        .map(Value::to_string)
        .ok_or_else(|| OdooError::internal("message_dict is missing the 'email_from' key"))?;
    let email_from_localpart = odoo_tools::mail::email_split(&email_from)
        .first()
        .map(String::as_str)
        .unwrap_or("")
        .split('@')
        .next()
        .unwrap_or("")
        .to_lowercase();
    if email_from_localpart == "mailer-daemon" {
        return Ok(true);
    }

    // detection based on content type
    let content_type = message_content_type_of(message)?;
    if content_type == "multipart/report" || content_type.contains("report-type=delivery-status") {
        return Ok(true);
    }

    Ok(false)
}

method! {
    /// `_detect_loop_sender_domain(self, email_from_normalized)` (mail_thread.py:1043):
    /// return the domain to be used to detect duplicated records created by
    /// alias.
    ///
    /// :param email_from_normalized: FROM of the incoming email, normalized
    pub async fn _detect_loop_sender_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_from_normalized: String = p.get("email_from_normalized", String::new())?;
        p.done()?;
        let domain = detect_loop_sender_domain_impl(recs, &email_from_normalized).await?;
        Ok(match domain {
            Some(domain) => Ret::Value(domain),
            None => Ret::None, // Python returns None when the primary email is missing
        })
    }
}

/// The body of [`_detect_loop_sender_domain`], shared with the loop detection.
pub(super) async fn detect_loop_sender_domain_impl(
    recs: &Records,
    email_from_normalized: &str,
) -> OdooResult<Option<Value>> {
    let primary_email = ret_value(
        recs.call("_mail_get_primary_email_field", &[], &Object::new()).await?,
        "_mail_get_primary_email_field",
    )?;
    if primary_email.is_truthy() {
        return Ok(Some(v!([v!([primary_email, "ilike", email_from_normalized])])));
    }
    log_info(format!("Primary email missing on {}", recs.model_name()));
    Ok(None)
}

method! {
    /// `_detect_loop_sender(self, message, message_dict, routes)` (mail_thread.py:1055):
    /// this method returns True if the incoming email should be ignored.
    ///
    /// The goal of this method is to prevent loops which can occur if an
    /// auto-replier send emails to Odoo.
    pub async fn _detect_loop_sender(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        let message_dict_value: Value = p.get("message_dict", Value::Null)?;
        let routes_value: Value = p.get("routes", Value::Null)?;
        p.done()?;
        let message_dict = Object::from_value(&message_dict_value)?;
        let routes = super::shared::routes_of_value(&routes_value)?;
        let ignored = detect_loop_sender_impl(recs, &message, &message_dict, &routes).await?;
        Ok(Ret::Value(v!(ignored)))
    }
}

/// The body of [`_detect_loop_sender`], shared with `message_process`.
pub(super) async fn detect_loop_sender_impl(
    recs: &Records,
    message: &Value,
    message_dict: &Object,
    routes: &[Route],
) -> OdooResult<bool> {
    let get_str_or_default = |key: &'static str, default: i64| {
        // `get_int(...) or default` — a falsy count falls back on the default
        async move {
            let value = ret_value(
                recs.env()
                    .model("ir.config_parameter")
                    .sudo(true)
                    .call("get_int", &[v!(key)], &Object::new())
                    .await?,
                "ir.config_parameter.get_int",
            )?;
            let value = value.as_i64().unwrap_or(0);
            Ok::<i64, OdooError>(if value == 0 { default } else { value })
        }
    };
    let email_from = message_dict
        .get("email_from")
        .map(Value::to_string)
        .filter(|from| !from.is_empty())
        .unwrap_or_default();
    if email_from.is_empty() {
        return Ok(false);
    }
    let email_from_normalized =
        odoo_tools::mail::email_normalize(&email_from, true).unwrap_or_else(|| email_from.clone());

    if recs
        .env()
        .model("mail.gateway.allowed")
        .sudo(true)
        .search_count(&v!([v!(["email_normalized", "=", email_from_normalized.as_str()])]), None)
        .await?
        != 0
    {
        return Ok(false);
    }

    // Detect the email address sent to many emails
    // Period in minutes in which we will look for <mail.mail>
    let loop_minutes = get_str_or_default("mail.gateway.loop.minutes", 120).await?;
    let loop_threshold = get_str_or_default("mail.gateway.loop.threshold", 20).await?;

    let create_date_limit = recs.env().cr().now().await?
        - odoo::TimeDelta::from_minutes(loop_minutes).to_chrono();
    let create_date_limit = Value::from(create_date_limit);
    let author_id = message_dict.get("author_id").and_then(Value::as_i64);

    // Search only once per model
    let mut model_res_ids: Vec<(String, Vec<i64>)> = Vec::new();
    for route in routes {
        // Python keeps the raw thread ids (`0 in thread_ids` finds the
        // record-creating routes; `None` does not match)
        let entry = model_res_ids
            .iter_mut()
            .find(|(model, _)| *model == route.model)
            .map(|(_, ids)| ids);
        match entry {
            Some(ids) => ids.push(route.thread_id.unwrap_or(0)),
            None => model_res_ids.push((route.model.clone(), vec![route.thread_id.unwrap_or(0)])),
        }
    }

    for (model_name, thread_ids) in model_res_ids {
        let model = recs.env().model(&model_name);
        if !has_method(&model, "_detect_loop_sender_domain") {
            continue;
        }

        let mut loop_new = false;
        let mut loop_update = false;
        let search_new = thread_ids.iter().any(|&thread_id| thread_id == 0);
        let doc_ids: Vec<i64> = thread_ids.iter().copied().filter(|id| *id != 0).collect();

        // search records created by email -> alias creating new records
        if search_new {
            let base_domain =
                detect_loop_sender_domain_impl(&model, &email_from_normalized).await?;
            if let Some(base_domain) = base_domain {
                let domain = Domain::and_all([
                    Domain::condition("create_date", ">=", create_date_limit.clone()),
                    Domain::new(&base_domain)?,
                ]);
                let mail_new_count = model
                    .sudo(true)
                    .search_count(&Value::from_vec(domain.iter_legacy()), None)
                    .await?;
                loop_new = mail_new_count >= loop_threshold;
            }
        }

        // search messages linked to email -> alias updating records
        if !doc_ids.is_empty() && !loop_new {
            let base_msg_domain = Domain::new(&v!([
                v!(["model", "=", model_name.as_str()]),
                v!(["res_id", "in", doc_ids.iter().copied().map(Value::Int).collect::<Vec<_>>()]),
                v!(["create_date", ">=", create_date_limit.clone()]),
                v!(["message_type", "=", "email"]),
            ]))?;
            let msg_domain = match author_id {
                Some(author_id) => {
                    Domain::condition("author_id", "=", Value::Int(author_id)).and_(base_msg_domain)
                }
                None => Domain::condition(
                    "email_from",
                    "in",
                    v!([email_from.as_str(), email_from_normalized.as_str()]),
                )
                .and_(base_msg_domain),
            };
            let mail_update_groups = ret_value(
                recs.env()
                    .model("mail.message")
                    .sudo(true)
                    .call(
                        "_read_group",
                        &[
                            Value::from_vec(msg_domain.iter_legacy()),
                            v!(["res_id"]),
                            v!(["__count"]),
                        ],
                        &Object::new(),
                    )
                    .await?,
                "mail.message._read_group",
            )?;
            if mail_update_groups.is_truthy() {
                loop_update = mail_update_groups
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .any(|group| {
                        group
                            .as_slice()
                            .and_then(|items| items.get(1))
                            .and_then(Value::as_i64)
                            .is_some_and(|count| count >= loop_threshold)
                    });
            }
        }

        if loop_new || loop_update {
            if loop_new {
                log_info(format!(
                    "--> ignored mail from {} to {} with Message-Id {}: created too many <{}>",
                    message_dict.get("email_from").map(Value::to_string).unwrap_or_default(),
                    message_dict.get("to").map(Value::to_string).unwrap_or_default(),
                    message_dict.get("message_id").map(Value::to_string).unwrap_or_default(),
                    model_name,
                ));
            }
            if loop_update {
                log_info(format!(
                    "--> ignored mail from {} to {} with Message-Id {}: too much replies on same <{}>",
                    message_dict.get("email_from").map(Value::to_string).unwrap_or_default(),
                    message_dict.get("to").map(Value::to_string).unwrap_or_default(),
                    message_dict.get("message_id").map(Value::to_string).unwrap_or_default(),
                    model_name,
                ));
            }
            let body = ret_value(
                recs.env()
                    .model("ir.qweb")
                    .call(
                        "_render",
                        &[
                            v!("mail.message_notification_limit_email"),
                            vals! {"email": message_dict.get("to").cloned().unwrap_or(Value::Null)}.into(),
                        ],
                        &vals! {"minimal_qcontext": v!(true), "raise_if_not_found": v!(false)},
                    )
                    .await?,
                "ir.qweb._render",
            )?;
            let references = format!(
                "{} {}",
                message_dict.get("message_id").map(Value::to_string).unwrap_or_default(),
                odoo_tools::mail::generate_tracking_message_id("loop-detection-bounce-email"),
            );
            recs
                .call(
                    "_routing_create_bounce_email",
                    &[v!(email_from.as_str()), body, message.clone()],
                    &vals! {"references": references},
                )
                .await?;
            return Ok(true);
        }
    }

    Ok(false)
}

method! {
    /// `_detect_loop_headers(self, msg_dict)` (mail_thread.py:1143): return
    /// True if the email must be ignored based on its headers.
    pub async fn _detect_loop_headers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let msg_dict_value: Value = p.get("msg_dict", Value::Null)?;
        p.done()?;
        let msg_dict = Object::from_value(&msg_dict_value)?;
        Ok(Ret::Value(detect_loop_headers_impl(&msg_dict)?.into()))
    }
}

/// The body of [`_detect_loop_headers`], shared with `message_process`.
pub(super) fn detect_loop_headers_impl(msg_dict: &Object) -> OdooResult<bool> {
    let required = |key: &str| -> OdooResult<String> {
        msg_dict
            .get(key)
            .map(Value::to_string)
            .ok_or_else(|| OdooError::internal(format!("msg_dict is missing the {key:?} key")))
    };
    let references = required("references")?;
    let in_reply_to = required("in_reply_to")?;
    let mut references = odoo_tools::mail::unfold_references(&references);
    references.push(in_reply_to);
    if references.iter().any(|reference| reference.contains("-loop-detection-bounce-email@")) {
        log_info("Email is a reply to the bounce notification, ignoring it.");
        return Ok(true);
    }
    Ok(false)
}

method! {
    /// `_detect_write_to_catchall(self, msg_dict)` (mail_thread.py:1153):
    /// return True if directly contacts catchall.
    pub async fn _detect_write_to_catchall(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let msg_dict_value: Value = p.get("msg_dict", Value::Null)?;
        p.done()?;
        let msg_dict = Object::from_value(&msg_dict_value)?;
        Ok(Ret::Value(detect_write_to_catchall_impl(recs, &msg_dict).await?.into()))
    }
}

/// The body of [`_detect_write_to_catchall`], shared with `message_route`.
pub(super) async fn detect_write_to_catchall_impl(recs: &Records, msg_dict: &Object) -> OdooResult<bool> {
    // Note: tweaked in stable to avoid doing two times same search due to bugfix
    // (see odoo/odoo#161782), to clean when reaching master
    let context = recs.env().context();
    let catchall_aliases = match context.get("mail_catchall_aliases") {
        Some(aliases) if aliases.is_truthy() => aliases.clone(),
        _ => Value::from_vec(
            recs.env()
                .model("mail.alias.domain")
                .search(&v!([]), 0, None, None)
                .await?
                .mapped("catchall_email")
                .await?,
        ),
    };

    let to = msg_dict
        .get("to")
        .map(Value::to_string)
        .ok_or_else(|| OdooError::internal("msg_dict is missing the 'to' key"))?;
    let email_to_list: Vec<String> = odoo_tools::mail::email_split(&to)
        .into_iter()
        .map(|email| odoo_tools::mail::email_normalize(&email, true).unwrap_or(email))
        .collect();
    let aliases: Vec<Value> = catchall_aliases.as_slice().unwrap_or_default().to_vec();
    let is_catchall = |email: &str| aliases.iter().any(|alias| alias.py_eq(&Value::from(email)));
    // check it does not directly contact catchall; either (legacy) strict aka
    // all TOs belong are catchall, either (optional) any catchall in all TOs
    if context.get("mail_catchall_write_any_to").is_some_and(Value::is_truthy) {
        return Ok(!aliases.is_empty() && email_to_list.iter().any(|email| is_catchall(email)));
    }
    Ok(!aliases.is_empty() && !email_to_list.is_empty() && email_to_list.iter().all(|email| is_catchall(email)))
}
