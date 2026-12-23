//! The message_post main flow of `mail.thread` (`mail_thread.py:2280-2655`):
//! `message_post` itself, its after-hook and the attachment preprocessing
//! (`_process_attachments_for_post`, `_create_attachments_for_post` and the
//! template-attachment extension point).
//!
//! The Python `body` parameter carries a `str` (escaped) or a `Markup`
//! (pre-rendered HTML); the port has no `Markup` type, so a `body_is_html`
//! flag (the Python escape hatch for RPC callers) or a non-string body value
//! marks the pre-rendered HTML — see the deviations in the status file.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, db_ids_of_value, rec_ids_value, ret_value};

/// `_mail_thread_customer` (mail_thread.py:147): subscribe the customer when
/// being in post recipients. The class attribute of the *concrete* model has
/// no override slot in the port yet, so the `mail.thread` default (the
/// constant of the `mail_thread.rs` unit) is used.
const MAIL_THREAD_CUSTOMER: bool = false;

/// `escape(body)`: escape a plain-text body; a non-string value stands for the
/// Python `Markup` (pre-rendered HTML) and is kept as-is.
pub(super) fn escape_body(body: &Value) -> Value {
    match body {
        Value::Str(text) => v!(odoo_tools::misc::html_escape(&Value::from(text.as_str()))),
        other => other.clone(),
    }
}

/// The `mail.message` field names of the registry (`self.env['mail.message']._fields`).
fn mail_message_fields(recs: &Records) -> OdooResult<std::collections::HashSet<String>> {
    Ok(recs
        .env()
        .registry()
        .get_model("mail.message")?
        .fields
        .keys()
        .cloned()
        .collect())
}

method! {
    /// `message_post(self, *, body='', subject=None, message_type='notification',
    /// email_from=None, author_id=None, parent_id=False, subtype_xmlid=None,
    /// subtype_id=False, partner_ids=None, partner_cc_ids=None,
    /// outgoing_email_to=False, incoming_email_to=False,
    /// incoming_email_cc=False, attachments=None, attachment_ids=None,
    /// body_is_html=False, tracking_values=None, **kwargs)`
    /// (mail_thread.py:2284): post a new message in an existing thread,
    /// returning the new mail.message. Extra keyword arguments are used either
    /// as default column values for the new mail.message record if they match
    /// mail.message fields, or propagated to notification methods if not.
    pub async fn message_post(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let body: Value = p.get("body", v!(""))?;
        let subject: Value = p.get("subject", Value::Null)?;
        let message_type: String = p.get("message_type", "notification".to_string())?;
        let email_from: Value = p.get("email_from", Value::Null)?;
        let author_id: Value = p.get("author_id", Value::Null)?;
        let parent_id: Value = p.get("parent_id", Value::Bool(false))?;
        let subtype_xmlid: Value = p.get("subtype_xmlid", Value::Null)?;
        let mut subtype_id: Value = p.get("subtype_id", Value::Bool(false))?;
        let partner_ids_value: Value = p.get("partner_ids", Value::Null)?;
        let partner_cc_ids_value: Value = p.get("partner_cc_ids", Value::Null)?;
        let outgoing_email_to: Value = p.get("outgoing_email_to", Value::Bool(false))?;
        let incoming_email_to: Value = p.get("incoming_email_to", Value::Bool(false))?;
        let incoming_email_cc: Value = p.get("incoming_email_cc", Value::Bool(false))?;
        let attachments: Value = p.get("attachments", Value::Null)?;
        let attachment_ids_value: Value = p.get("attachment_ids", Value::Null)?;
        let body_is_html: bool = p.get("body_is_html", false)?;
        let tracking_values: Value = p.get("tracking_values", Value::Null)?;
        let (_rest_args, kwargs) = p.remaining();

        recs.ensure_one()?; // should always be posted on a record, use message_notify if no record

        // preliminary value safety check
        recs
            .call(
                "_raise_for_invalid_parameters",
                &[Value::from_vec(kwargs.keys().map(|key| v!(key.as_str())).collect::<Vec<_>>())],
                &vals! {"forbidden_names": v!(["model", "res_id", "subtype"])},
            )
            .await?;
        // `not self.id` — a record only exists on its database id
        let has_id = matches!(recs.id().ok(), Some(Id::Db(id)) if id != 0);
        if recs.model_name() == "mail.thread" || !has_id {
            return Err(OdooError::user(
                "Posting a message should be done on a business document. Use message_notify to send a notification to an user.",
            )); // Python ValueError
        }
        if message_type == "user_notification" {
            return Err(OdooError::user("Use message_notify to send a notification to an user."));
        }
        if message_type != "tracking" && tracking_values.is_truthy() {
            return Err(OdooError::user("Posting with tracking should be done using tracking message type"));
        }
        let partner_ids: Vec<i64> = match &partner_ids_value {
            Value::Array(_) | Value::Tuple(_) => partner_ids_value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(|pid| {
                    pid.as_i64()
                        .ok_or_else(|| OdooError::user(format!(
                            "Posting a message should receive partners as a list of IDs (received {})",
                            partner_ids_value.py_repr(),
                        )))
                })
                .collect::<OdooResult<Vec<_>>>()?,
            other if other.is_truthy() => {
                return Err(OdooError::user(format!(
                    "Posting a message should receive partners as a list of IDs (received {})",
                    partner_ids_value.py_repr(),
                )))
            }
            _ => Vec::new(),
        };
        if attachments.is_truthy() {
            // attachments should be a list (or tuples) of 3-elements list (or tuple)
            let items = attachments.as_slice().unwrap_or_default();
            let format_error = !items.iter().all(|attachment| {
                matches!(attachment.as_slice(), Some(items) if items.len() == 2 || items.len() == 3)
            });
            if format_error {
                return Err(OdooError::user(format!(
                    "Posting a message should receive attachments as a list of list or tuples (received {})",
                    attachment_ids_value.py_repr(),
                )));
            }
        }
        let _attachment_ids: Vec<i64> = match &attachment_ids_value {
            Value::Array(_) | Value::Tuple(_) => attachment_ids_value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(|aid| {
                    aid.as_i64()
                        .ok_or_else(|| OdooError::user(format!(
                            "Posting a message should receive attachments records as a list of IDs (received {})",
                            attachment_ids_value.py_repr(),
                        )))
                })
                .collect::<OdooResult<Vec<_>>>()?,
            other if other.is_truthy() => {
                return Err(OdooError::user(format!(
                    "Posting a message should receive attachments records as a list of IDs (received {})",
                    attachment_ids_value.py_repr(),
                )))
            }
            _ => Vec::new(),
        };
        let mut partner_cc_ids: Vec<i64> = match &partner_cc_ids_value {
            Value::Array(_) | Value::Tuple(_) => partner_cc_ids_value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(|pid| {
                    pid.as_i64()
                        .ok_or_else(|| OdooError::user(format!(
                            "Posting a message should receive copy carbon partners as a list of IDs (received {})",
                            partner_cc_ids_value.py_repr(),
                        )))
                })
                .collect::<OdooResult<Vec<_>>>()?,
            other if other.is_truthy() => {
                // the Python message quotes `repr(partner_ids)`, not the cc list
                return Err(OdooError::user(format!(
                    "Posting a message should receive copy carbon partners as a list of IDs (received {})",
                    partner_ids_value.py_repr(),
                )))
            }
            _ => Vec::new(),
        };
        // If a partner is in "To" and "Cc", "To" wins.
        partner_cc_ids.retain(|pid| !partner_ids.contains(pid));
        let all_partner_ids: Vec<i64> = partner_ids.iter().copied().chain(partner_cc_ids.iter().copied()).collect();

        // split message additional values from notify additional values
        let message_fields = mail_message_fields(recs)?;
        let mut msg_kwargs = Object::new();
        let mut notif_kwargs = Object::new();
        for (key, val) in &kwargs {
            if message_fields.contains(key) {
                msg_kwargs.insert(key.clone(), val.clone());
            } else {
                notif_kwargs.insert(key.clone(), val.clone());
            }
        }

        // Add lang to context immediately since it will be useful in various flows later
        let recs = match recs.call("_fallback_lang", &[], &Object::new()).await? {
            Ret::Records(recs) => recs,
            _ => recs.clone(),
        };

        // Find the message's author
        let guest = match recs.env().model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await? {
            Ret::Records(guest) if !guest.is_empty() => Some(guest),
            _ => None,
        };
        let author_id_is_falsy = !author_id.is_truthy();
        let user_is_public = ret_value(
            recs.env().user().call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?
        .is_truthy();
        let (author_guest_id, author_id, email_from) = if author_id_is_falsy && user_is_public && guest.is_some() {
            let author_guest_id = match &guest {
                Some(guest) => db_id(&guest.id()?)?,
                None => 0,
            };
            (Value::Int(author_guest_id), Value::Bool(false), Value::Bool(false))
        } else {
            // author_id, email_from = self._message_compute_author(author_id, email_from)
            let computed = ret_value(
                recs
                    .call("_message_compute_author", &[author_id.clone(), email_from.clone()], &Object::new())
                    .await?,
                "_message_compute_author",
            )?;
            let computed = computed
                .as_slice()
                .ok_or_else(|| OdooError::internal("_message_compute_author should return (author_id, email_from)"))?
                .to_vec();
            (
                Value::Bool(false),
                computed.first().cloned().unwrap_or(Value::Bool(false)),
                computed.get(1).cloned().unwrap_or(Value::Bool(false)),
            )
        };

        if subtype_xmlid.is_truthy() {
            subtype_id = ret_value(
                recs.env().model("ir.model.data").call("_xmlid_to_res_id", &[subtype_xmlid.clone()], &Object::new()).await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
        }
        if !subtype_id.is_truthy() {
            subtype_id = ret_value(
                recs.env().model("ir.model.data").call("_xmlid_to_res_id", &[v!("mail.mt_note")], &Object::new()).await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
        }

        // automatically subscribe recipients if asked to
        let context = recs.env().context();
        let autofollow = context.get("mail_post_autofollow").is_some_and(Value::is_truthy);
        let autofollow_disabled = matches!(context.get("mail_post_autofollow"), Some(value) if !value.is_truthy());
        if autofollow && !all_partner_ids.is_empty() {
            recs.call(
                "message_subscribe",
                &[],
                &vals! {"partner_ids": Value::from_vec(all_partner_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>())},
            )
            .await?;
        } else if !all_partner_ids.is_empty() && !autofollow_disabled && MAIL_THREAD_CUSTOMER {
            // `self._mail_thread_customer` — the class attribute has no
            // per-class override slot in the port yet; the mail.thread default
            // (`False`, the constant below) is used, so this branch stays
            // unreachable until class attributes cross the registry (see the
            // status file). The Python body is kept for the integrator:
            //   customer = self._mail_get_customer()
            //   if customer.id in all_partner_ids:
            //       self.message_subscribe(partner_ids=customer.ids)
        }

        let mut msg_values = msg_kwargs;
        if !msg_values.contains_key("email_add_signature") {
            msg_values.insert("email_add_signature".to_string(), v!(true));
        }
        let user_is_internal = ret_value(
            recs.env().user().call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?
        .is_truthy();
        if body_is_html && user_is_internal {
            log::warn!(
                target: "odoo.addons.mail.models.mail_thread",
                "Posting HTML message using body_is_html=True, use a Markup object instead (user: {})",
                recs.env().uid(),
            );
        }
        let body_html = if body_is_html {
            // `body = Markup(body)` — pre-rendered HTML
            body.clone()
        } else {
            escape_body(&body)
        };
        let parent_id_computed = ret_value(
            recs.call("_message_compute_parent_id", &[parent_id.clone()], &Object::new()).await?,
            "_message_compute_parent_id",
        )?;
        msg_values.extend([
            // author
            ("author_id".to_string(), author_id.clone()),
            ("author_guest_id".to_string(), author_guest_id.clone()),
            ("email_from".to_string(), email_from.clone()),
            // document
            ("model".to_string(), v!(recs.model_name())),
            ("res_id".to_string(), v!(db_id(&recs.id()?)?)),
            // content
            ("body".to_string(), body_html.clone()), // escape if text, keep if markup
            ("message_type".to_string(), v!(message_type.as_str())),
            ("parent_id".to_string(), parent_id_computed.clone()),
            ("subject".to_string(), if subject.is_truthy() { subject.clone() } else { Value::Bool(false) }),
            ("subtype_id".to_string(), subtype_id.clone()),
            ("tracking_values".to_string(), tracking_values.clone()),
            // recipients
            ("partner_ids".to_string(), Value::from_vec(partner_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>())),
            ("partner_cc_ids".to_string(), Value::from_vec(partner_cc_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>())),
            ("incoming_email_to".to_string(), incoming_email_to.clone()),
            ("incoming_email_cc".to_string(), incoming_email_cc.clone()),
            ("outgoing_email_to".to_string(), outgoing_email_to.clone()),
        ]);
        // add default-like values afterwards, to avoid useless queries
        let self_key = db_id(&recs.id()?)?.to_string();
        if !msg_values.contains_key("record_alias_domain_id") {
            let alias_domains = ret_value(
                recs.sudo(true).call(
                    "_mail_get_alias_domains",
                    &[],
                    &vals! {"default_company": rec_ids_value(&recs.env().company().await?)?},
                )
                .await?,
                "_mail_get_alias_domains",
            )?;
            msg_values.insert(
                "record_alias_domain_id".to_string(),
                Object::from_value(&alias_domains)?
                    .get(&self_key)
                    .and_then(Value::as_i64)
                    .map_or(Value::Bool(false), Value::Int),
            );
        }
        if !msg_values.contains_key("record_company_id") {
            let record_companies = ret_value(
                recs.call("_mail_get_companies", &[], &vals! {"default": rec_ids_value(&recs.env().company().await?)?})
                    .await?,
                "_mail_get_companies",
            )?;
            msg_values.insert(
                "record_company_id".to_string(),
                Object::from_value(&record_companies)?
                    .get(&self_key)
                    .and_then(Value::as_i64)
                    .map_or(Value::Bool(false), Value::Int),
            );
        }
        if !msg_values.contains_key("reply_to") {
            let reply_to_map = ret_value(
                recs.call(
                    "_notify_get_reply_to",
                    &[],
                    &vals! {"default": email_from.clone(), "author_id": author_id.clone()},
                )
                .await?,
                "_notify_get_reply_to",
            )?;
            msg_values.insert(
                "reply_to".to_string(),
                Object::from_value(&reply_to_map)?
                    .get(&self_key)
                    .cloned()
                    .unwrap_or(Value::Bool(false)),
            );
        }

        let attachments_update = ret_value(
            recs.call(
                "_process_attachments_for_post",
                &[attachments.clone(), attachment_ids_value.clone(), Value::Object(msg_values.clone())],
                &Object::new(),
            )
            .await?,
            "_process_attachments_for_post",
        )?;
        for (key, value) in Object::from_value(&attachments_update)? {
            msg_values.insert(key, value);
        }
        if tracking_values.is_truthy() {
            // generate trackings in body so that 'body' is reliable in msg_vals
            let body_with_trackings = ret_value(
                recs.call(
                    "_message_compute_body_with_trackings",
                    &[msg_values.get("body").cloned().unwrap_or(Value::Null), tracking_values],
                    &Object::new(),
                )
                .await?,
                "_message_compute_body_with_trackings",
            )?;
            msg_values.insert("body".to_string(), body_with_trackings);
        }
        let new_message = match recs.call("_message_create", &[Value::from_vec([Value::Object(msg_values.clone())])], &Object::new()).await? {
            Ret::Records(new_message) => new_message,
            _ => return Err(OdooError::internal("_message_create did not return records")),
        };

        // subscribe author(s) so that they receive answers; do it only when it is
        // a manual post by the author (aka not a system notification, not a message
        // posted 'in behalf of'). Limit to active and internal partners, as external
        // customers should be proposed through suggested recipients.
        let author_subscribe = !recs
            .env()
            .context()
            .get("mail_post_autofollow_author_skip")
            .is_some_and(Value::is_truthy)
            && !matches!(msg_values.get("message_type").map(Value::to_string).unwrap_or_default().as_str(),
                "notification" | "user_notification" | "auto_comment" | "out_of_office")
            && subtype_id.py_eq(&ret_value(
                recs.env().model("ir.model.data").call("_xmlid_to_res_id", &[v!("mail.mt_comment")], &Object::new()).await?,
                "ir.model.data._xmlid_to_res_id",
            )?);
        if author_subscribe {
            // TDE note: somehow propagate "real author" ?
            let real_author = match recs
                .call(
                    "_message_compute_real_author",
                    &[msg_values.get("author_id").cloned().unwrap_or(Value::Null)],
                    &Object::new(),
                )
                .await?
            {
                Ret::Records(real_author) => real_author,
                _ => return Err(OdooError::internal("_message_compute_real_author did not return records")),
            };
            let real_author_is_truthy = !real_author.is_empty();
            let partner_share = if real_author_is_truthy {
                real_author.get("partner_share").await?.is_truthy()
            } else {
                true
            };
            if real_author_is_truthy && !partner_share {
                recs.call(
                    "_message_subscribe",
                    &[],
                    &vals! {"partner_ids": rec_ids_value(&real_author)?},
                )
                .await?;
            }
        }

        recs.call("_message_post_after_hook", &[rec_ids_value(&new_message)?], &Object::new()).await?;
        recs.call("_notify_thread", &[rec_ids_value(&new_message)?], &notif_kwargs).await?;
        Ok(Ret::Records(new_message))
    }
}

method! {
    /// `_message_post_after_hook(self, message)` (mail_thread.py:2479): hook to
    /// add custom behavior after having posted the message. Both message and
    /// computed value are given, to try to lessen query count by using
    /// already-computed values instead of having to rebrowse things. The
    /// message crosses the `Value` boundary as its ids.
    pub async fn _message_post_after_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        p.done()?;
        let message_ids = db_ids_of_value(&message_value);
        let context = recs.env().context();
        // `isinstance(poll_values := self.env.context.get("mail_create_poll_values"), PollValues)`
        // — the poll values dict crosses as an object
        if let Some(poll_values) = context.get("mail_create_poll_values") {
            if let Value::Object(poll_values) = poll_values {
                // sudo: mail.poll - can create a poll on an accessible thread.
                let mut values = poll_values.clone();
                values.insert(
                    "start_message_id".to_string(),
                    message_ids.first().map_or(Value::Bool(false), |id| Value::Int(*id)),
                );
                recs.env().model("mail.poll").sudo(true).create(vec![values]).await?;
                return Ok(Ret::None);
            }
        }
        if let Some(poll_value) = context.get("mail_end_poll") {
            if poll_value.is_truthy() {
                // sudo: mail.poll - can close a poll on an accessible thread.
                let poll = recs.env().model("mail.poll").browse(
                    message_ids.clone().into_iter().map(Id::Db).collect::<Vec<_>>(),
                );
                poll.sudo(true)
                    .set(
                        "end_message_id",
                        db_ids_of_value(&message_value).first().map_or(Value::Bool(false), |id| Value::Int(*id)),
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_message_mail_after_hook(self, mails)` (mail_thread.py:2490): hook to
    /// add custom behavior after having sent an mass mailing. The mail.mail
    /// records cross the `Value` boundary as their ids.
    ///
    /// :param mail.mail mails: mail.mail records about to be sent
    pub async fn _message_mail_after_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _mails: Value = p.get("mails", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `_process_attachments_for_post(self, attachments, attachment_ids,
    /// message_values)` (mail_thread.py:2496): preprocess attachments for
    /// MailTread.message_post() or MailMail.create(). Purpose is to
    ///
    ///   * transfer attachments given by ``attachment_ids`` from the composer
    ///     to the record (if any);
    ///   * limit attachments manipulation when being a shared user: only those
    ///     created by the user and linked to the composer are considered;
    ///   * create attachments from ``attachments``. If those are linked to the
    ///     content (body) through CIDs body is updated. CIDs are found and
    ///     replaced by links to web/image as CIDs are not supported as it.
    ///
    /// Note that attachments are created/written in sudo as we consider at this
    /// point access is granted on related record and/or to post the linked
    /// message. The caller must verify the access rights accordingly. Indeed
    /// attachments rights are stricter than message rights which may lead to
    /// ACLs issues e.g. when posting on a readonly document or replying to
    /// a notification on a private document.
    ///
    /// :return: new values for message: 'attachment_ids' and optionally 'body'
    ///     if CIDs have been transformed
    pub async fn _process_attachments_for_post(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachments_value: Value = p.get("attachments", Value::Null)?;
        let attachment_ids_value: Value = p.get("attachment_ids", Value::Null)?;
        let message_values_value: Value = p.get("message_values", Value::Null)?;
        p.done()?;
        let message_values = Object::from_value(&message_values_value)?;
        let mut attachment_ids: Vec<i64> = db_ids_of_value(&attachment_ids_value);

        // allow calling as a model method using model/res_id
        let (model, res_id) = match message_values.get("res_id") {
            Some(res_id) => (
                message_values.get("model").map(Value::to_string).unwrap_or_default(),
                res_id.as_i64(),
            ),
            None => {
                recs.ensure_one()?;
                (recs.model_name().to_string(), db_id(&recs.id()?).ok())
            }
        };
        // the body of message_values was escaped / rendered by the caller
        // (message_post, message_notify) before this call, so the Python
        // `escape(...)` — a no-op on the Markup it produced — is a keep-as-is
        let body = match message_values.get("body") {
            Some(body) if body.is_truthy() => {
                let body_text = body.to_string();
                if odoo_tools::mail::is_html_empty(Some(&body_text)) {
                    String::new()
                } else {
                    body_text
                }
            }
            _ => String::new(),
        };

        let mut m2m_attachment_ids: Vec<Value> = Vec::new();
        if !attachment_ids.is_empty() {
            // taking advantage of cache looks better in this case, to check
            let uid = recs.env().uid();
            let filtered_attachment_ids = recs
                .env()
                .model("ir.attachment")
                .sudo(true)
                .browse(attachment_ids.iter().copied().map(Id::Db).collect::<Vec<_>>())
                .filtered(|attachment| {
                    Box::pin(async move {
                        let res_model = attachment.get("res_model").await?.to_string();
                        let create_uid = attachment.recs("create_uid").await?;
                        let create_uid_id = create_uid.id().ok().and_then(|id| id.as_i64());
                        Ok((res_model == "mail.compose.message" || res_model == "mail.scheduled.message")
                            && create_uid_id == Some(uid))
                    })
                })
                .await?;
            // update filtered (pending) attachments to link them to the proper record
            if !filtered_attachment_ids.is_empty() {
                filtered_attachment_ids
                    .write(vals! {
                        "res_model": model.as_str(),
                        "res_id": res_id.map_or(Value::Bool(false), Value::Int),
                    })
                    .await?;
            }
            // prevent public and portal users from using attachments that are not theirs
            let user_is_internal = ret_value(
                recs.env().user().call("_is_internal", &[], &Object::new()).await?,
                "res.users._is_internal",
            )?
            .is_truthy();
            if !user_is_internal {
                attachment_ids = filtered_attachment_ids.int_ids()?;
            }
            for att_id in &attachment_ids {
                m2m_attachment_ids.push(Value::from_vec([v!(4), Value::Int(*att_id)]));
            }
        }

        // Handle attachments parameter, that is a dictionary of attachments
        let mut return_values = Object::new();
        if attachments_value.is_truthy() {
            // generate
            let mut body_cids: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut body_filenames: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut root_dom = None;
            if !body.is_empty() {
                let (dom, root, _single) = odoo_tools::mail::fromstring(&body)?;
                // first list all attachments that will be needed in body
                for node in dom.iter_elements_tagged(root, "img") {
                    let src = dom.attr(node, "src").unwrap_or_default();
                    if let Some(cid) = src.strip_prefix("cid:") {
                        body_cids.insert(cid.to_string());
                    } else if let Some(filename) = dom.attr(node, "data-filename") {
                        if !filename.is_empty() {
                            body_filenames.insert(filename.to_string());
                        }
                    }
                }
                root_dom = Some((dom, root));
            }

            let mut attachement_values_list: Vec<Object> = Vec::new();
            let mut attachement_extra_list: Vec<Value> = Vec::new();
            // generate values
            for attachment in attachments_value.as_slice().unwrap_or_default() {
                let Some(items) = attachment.as_slice() else {
                    continue;
                };
                let (name, content, cid, info) = match items.len() {
                    2 => (
                        items[0].to_string(),
                        items[1].clone(),
                        Value::Bool(false),
                        Object::new(),
                    ),
                    3 => {
                        let info = match &items[2] {
                            Value::Object(info) => info.clone(),
                            _ => Object::new(),
                        };
                        let cid = if items[2].is_truthy() {
                            info.get("cid").cloned().unwrap_or(Value::Bool(false))
                        } else {
                            Value::Bool(false)
                        };
                        (items[0].to_string(), items[1].clone(), cid, info)
                    }
                    _ => continue,
                };

                let content_bytes: Vec<u8> = match &content {
                    Value::Str(text) => text.as_bytes().to_vec(),
                    // `isinstance(content, EmailMessage): content = content.as_bytes()`
                    // — forwarded messages cross this unit as raw bytes already
                    Value::Binary(bytes) => bytes.as_slice().to_vec(),
                    Value::Null => continue,
                    other => other.to_string().into_bytes(),
                };
                let mut attachement_values = vals! {
                    "name": name.as_str(),
                    "raw": Value::binary(content_bytes),
                    "type": "binary",
                    "description": name.as_str(),
                    "res_model": model.as_str(),
                    "res_id": res_id.map_or(Value::Bool(false), Value::Int),
                };
                let cid_str = cid.as_str().filter(|cid| !cid.is_empty()).map(str::to_string);
                let mut token = Value::Bool(false);
                if cid_str.as_ref().is_some_and(|cid| body_cids.contains(cid))
                    || (!name.is_empty() && body_filenames.contains(&name))
                {
                    token = ret_value(
                        recs.env().model("ir.attachment").call("_generate_access_token", &[], &Object::new()).await?,
                        "ir.attachment._generate_access_token",
                    )?;
                    attachement_values.insert("access_token".to_string(), token.clone());
                }
                attachement_values_list.push(attachement_values);

                // keep cid, name list and token synced with attachement_values_list length to match ids latter
                attachement_extra_list.push(Value::from_vec([
                    cid.clone(),
                    v!(name.as_str()),
                    token.clone(),
                    Value::Object(info),
                ]));
            }

            let new_attachments = match recs
                .call(
                    "_create_attachments_for_post",
                    &[
                        Value::from_vec(attachement_values_list.into_iter().map(Value::Object).collect::<Vec<_>>()),
                        Value::from_vec(attachement_extra_list.clone()),
                    ],
                    &Object::new(),
                )
                .await?
            {
                Ret::Records(new_attachments) => new_attachments,
                _ => return Err(OdooError::internal("_create_attachments_for_post did not return records")),
            };
            let mut attach_cid_mapping: std::collections::HashMap<String, (i64, Value)> =
                std::collections::HashMap::new();
            let mut attach_name_mapping: std::collections::HashMap<String, (i64, Value)> =
                std::collections::HashMap::new();
            for (attachment, extra) in new_attachments.iter().zip(attachement_extra_list.iter()) {
                let extra_items = extra.as_slice().unwrap_or_default();
                let cid = extra_items.first().cloned().unwrap_or(Value::Bool(false));
                let name = extra_items.get(1).cloned().unwrap_or(Value::Bool(false));
                let token = extra_items.get(2).cloned().unwrap_or(Value::Bool(false));
                let attachment_id = db_id(&attachment.id()?)?;
                if let Some(cid) = cid.as_str().filter(|cid| !cid.is_empty()) {
                    attach_cid_mapping.insert(cid.to_string(), (attachment_id, token.clone()));
                }
                let name = name.as_str().unwrap_or_default();
                if !name.is_empty() {
                    attach_name_mapping.insert(name.to_string(), (attachment_id, token.clone()));
                }
                m2m_attachment_ids.push(Value::from_vec([v!(4), Value::Int(attachment_id)]));
            }

            // note: right know we are only taking attachments and ignoring attachment_ids.
            if (!body_cids.is_empty() || !body_filenames.is_empty()) && !body.is_empty() {
                if let Some((mut dom, root)) = root_dom {
                    let mut postprocessed = false;
                    for node in dom.iter_elements_tagged(root, "img") {
                        let mut att_id: Option<i64> = None;
                        let mut token = Value::Bool(false);
                        let src = dom.attr(node, "src").unwrap_or_default();
                        if let Some(cid) = src.strip_prefix("cid:") {
                            if let Some((found_id, found_token)) = attach_cid_mapping.get(cid) {
                                att_id = Some(*found_id);
                                token = found_token.clone();
                            }
                        }
                        let data_filename = dom.attr(node, "data-filename").unwrap_or_default();
                        if (att_id.is_none() || !token.is_truthy()) && !data_filename.is_empty() {
                            if let Some((found_id, found_token)) = attach_name_mapping.get(data_filename) {
                                att_id = Some(*found_id);
                                token = found_token.clone();
                            }
                        }
                        if let Some(att_id) = att_id {
                            if token.is_truthy() {
                                let token_str = token.as_str().unwrap_or_default();
                                dom.set_attr(
                                    node,
                                    "src",
                                    Some(&format!("/web/image/{att_id}?access_token={token_str}")),
                                );
                                postprocessed = true;
                            }
                        }
                    }
                    if postprocessed {
                        // tostring being a raw string, we have to respect I/O and return
                        // a valid Markup — lxml.html.tostring uses the html method
                        return_values.insert(
                            "body".to_string(),
                            v!(odoo_tools::mail::dom_serialize(&dom, root, "html")),
                        );
                    }
                }
            }
        }
        return_values.insert(
            "attachment_ids".to_string(),
            Value::from_vec(m2m_attachment_ids),
        );
        Ok(Ret::Value(Value::Object(return_values)))
    }
}

method! {
    /// `_create_attachments_for_post(self, values_list, extra_list)`
    /// (mail_thread.py:2636): ease tweaking attachment creation when
    /// processing them in posting process. Mainly meant for stable version, to
    /// be cleaned when reaching master.
    pub async fn _create_attachments_for_post(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values_list_value: Value = p.get("values_list", Value::Null)?;
        let _extra_list: Value = p.get("extra_list", Value::Null)?;
        p.done()?;
        let values_list = values_list_value
            .as_slice()
            .unwrap_or_default()
            .iter()
            .map(Object::from_value)
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Ret::Records(recs.env().model("ir.attachment").sudo(true).create(values_list).await?))
    }
}

method! {
    /// `_process_attachments_for_template_post(self, mail_template)`
    /// (mail_thread.py:2642): model specific management of attachments used
    /// with template attachments generation in addition to reports. Only usage
    /// currently is for EDI in accounting. The template crosses the `Value`
    /// boundary as its ids.
    ///
    /// :return: a dictionary based on self.ids (optional). For each given key,
    ///   value should be a dict holding 'attachments' and 'attachment_ids'
    ///   keys
    pub async fn _process_attachments_for_template_post(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _mail_template: Value = p.get("mail_template", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}
