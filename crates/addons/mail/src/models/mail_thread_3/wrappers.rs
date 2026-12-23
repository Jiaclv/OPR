//! The message post wrappers of `mail.thread` (`mail_thread.py:2657-3041`):
//! `message_mail_with_source`, `message_post_with_source` (the template / QWeb
//! view driven mass mail and posts), `message_notify`, `_message_log_with_view`
//! and `_message_log`.
//!
//! The recordsets crossing the dynamic calls travel as ids: the source
//! `(template, view)` pair of `_get_source_from_ref`, the created
//! `mail.mail` / `mail.message` records, the bodies dicts of
//! `_render_template_qweb_view` (keyed by record id) and the per-record dicts
//! of `_message_log`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, db_ids_of_value, rec_ids_value, ret_value};

/// `_logger = logging.getLogger(__name__)` (mail_thread.py:67).
fn logger() -> odoo::netsvc::Logger {
    odoo::netsvc::Logger::new("odoo.addons.mail.models.mail_thread")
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

/// The `(template, view)` pair of `_get_source_from_ref(source_ref)` — both
/// cross as their ids.
async fn source_from_ref(recs: &Records, source_ref: &Value) -> OdooResult<(Value, Value)> {
    let sources = ret_value(
        recs.call("_get_source_from_ref", &[source_ref.clone()], &Object::new()).await?,
        "_get_source_from_ref",
    )?;
    let items = sources
        .as_slice()
        .ok_or_else(|| OdooError::internal("_get_source_from_ref should return (template, view)"))?
        .to_vec();
    Ok((
        items.first().cloned().unwrap_or(Value::Bool(false)),
        items.get(1).cloned().unwrap_or(Value::Bool(false)),
    ))
}

/// The `mail.render.mixin._render_template_qweb_view(view, model, ids,
/// add_context=render_values)` bodies dict, keyed by record id.
async fn render_template_qweb_view(
    recs: &Records,
    view: &Value,
    render_values: &Value,
) -> OdooResult<Object> {
    let bodies = ret_value(
        recs.env()
            .model("mail.render.mixin")
            .call(
                "_render_template_qweb_view",
                &[view.clone(), v!(recs.model_name()), rec_ids_value(recs)?],
                &vals! {"add_context": render_values.clone()},
            )
            .await?,
        "mail.render.mixin._render_template_qweb_view",
    )?;
    Object::from_value(&bodies)
}

/// The `(render_values, kwargs)` pair `_get_message_parameters_updated_for_rendering`
/// returns; the remaining kwargs of the caller propagate through the dynamic
/// call kwargs (Python `**kwargs`).
async fn updated_rendering_parameters(
    recs: &Records,
    source_ref: &Value,
    template: &Value,
    view: &Value,
    render_values: &Value,
    kwargs: Object,
) -> OdooResult<(Value, Object)> {
    let mut call_kwargs = vals! {
        "source_template": template.clone(),
        "source_view": view.clone(),
        "render_values": render_values.clone(),
    };
    for (key, value) in &kwargs {
        call_kwargs.insert(key.clone(), value.clone());
    }
    let updated = ret_value(
        recs.call("_get_message_parameters_updated_for_rendering", &[source_ref.clone()], &call_kwargs).await?,
        "_get_message_parameters_updated_for_rendering",
    )?;
    match updated {
        Value::Array(items) if items.len() == 2 => {
            let render_values = items[0].clone();
            let kwargs = Object::from_value(&items[1])?;
            Ok((render_values, kwargs))
        }
        other => Err(OdooError::internal(format!(
            "_get_message_parameters_updated_for_rendering should return (render_values, kwargs), got {}",
            other.py_repr(),
        ))),
    }
}

method! {
    /// `message_mail_with_source(self, source_ref, *, render_values=None,
    /// message_type='notification', auto_commit=False, **kwargs)`
    /// (mail_thread.py:2661): send a mass mail on self, using an external
    /// source to render part of the content. It can be either a
    /// 'mail.template', either a view used to render the body using QWeb.
    ///
    /// SPOILER: this method currently calls a composer in a loop when using a
    /// view even if it is suboptimal. This is due to current composer
    /// implementation.. This will be cleaned soon to optimize mass mailing
    /// through mail.thread and lessen usage of composer itself.
    ///
    /// Default values
    /// * subtype_id: will be False, forced by composer in mass mode;
    ///
    /// :return: created mail.mail records, as sudo
    pub async fn message_mail_with_source(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let source_ref: Value = p.get("source_ref", Value::Null)?;
        let render_values_value: Value = p.get("render_values", Value::Null)?;
        let message_type: String = p.get("message_type", "notification".to_string())?;
        let auto_commit: bool = p.get("auto_commit", false)?;
        let (_rest_args, kwargs) = p.remaining();

        let (template, view) = source_from_ref(recs, &source_ref).await?;
        // render_values, kwargs = self._get_message_parameters_updated_for_rendering(...)
        let (render_values, mut kwargs) =
            updated_rendering_parameters(recs, &source_ref, &template, &view, &render_values_value, kwargs).await?;

        // preliminary value safety check
        recs
            .call(
                "_raise_for_invalid_parameters",
                &[Value::from_vec(kwargs.keys().map(|key| v!(key.as_str())).collect::<Vec<_>>())],
                &vals! {"forbidden_names": v!([
                    "body", "composition_mode", "incoming_email_cc", "incoming_email_to",
                    "model", "res_id", "outgoing_email_to", "values",
                ])},
            )
            .await?;

        // with a view, render bodies in batch (template is managed by composer)
        let bodies = if view.is_truthy() {
            render_template_qweb_view(recs, &view, &render_values).await?
        } else {
            Object::new()
        };

        // Prepare composer values for creation
        // `kwargs.pop('subtype_id', False) or self.env['ir.model.data']._xmlid_to_res_id('mail.mt_note')`
        let subtype_id = match kwargs.shift_remove("subtype_id") {
            Some(subtype_id) if subtype_id.is_truthy() => subtype_id,
            _ => ret_value(
                recs.env().model("ir.model.data").call("_xmlid_to_res_id", &[v!("mail.mt_note")], &Object::new()).await?,
                "ir.model.data._xmlid_to_res_id",
            )?,
        };
        let mut composer_values = vals! {
            "composition_mode": "mass_mail",
            "message_type": message_type.as_str(),
            // subtype is not really used in mass mail mode as it is used mainly
            // when posting, but keep it in case it is used in post send
            "subtype_id": subtype_id,
        };
        for (key, value) in kwargs {
            composer_values.insert(key, value);
        }
        let template_id = if template.is_truthy() {
            db_ids_of_value(&template).first().map_or(Value::Bool(false), |id| Value::Int(*id))
        } else {
            Value::Bool(false)
        };

        let mut mails_su_ids: Vec<i64> = Vec::new();
        // `for subset in [self] if template else self:` — one batch when a
        // template manages the rendering, one post per record otherwise
        let subsets: Vec<Records> = if template.is_truthy() {
            vec![recs.clone()]
        } else {
            recs.iter().collect()
        };
        for subset in subsets {
            let composer_ctx = vals! {
                "default_composition_mode": "mass_mail",
                "default_model": recs.model_name(),
                "default_template_id": template_id.clone(),
                "default_res_ids": rec_ids_value(&subset)?,
            };
            if !template.is_truthy() {
                composer_values.insert(
                    "body".to_string(),
                    bodies
                        .get(&db_id(&subset.id()?)?.to_string())
                        .cloned()
                        .unwrap_or(Value::Bool(false)),
                );
            }
            let composer = recs
                .env()
                .model("mail.compose.message")
                .with_context(composer_ctx)
                .create(vec![composer_values.clone()])
                .await?;
            let sent = ret_value(
                composer.call("_action_send_mail", &[], &vals! {"auto_commit": auto_commit}).await?,
                "mail.compose.message._action_send_mail",
            )?;
            let sent_items = sent
                .as_slice()
                .ok_or_else(|| OdooError::internal("_action_send_mail should return (mails, messages)"))?
                .to_vec();
            // mails_su += mails_as_sudo
            mails_su_ids.extend(db_ids_of_value(sent_items.first().unwrap_or(&Value::Bool(false))));
        }
        Ok(Ret::Records(recs.env().model("mail.mail").sudo(true).browse(
            mails_su_ids.into_iter().map(Id::Db).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `message_post_with_source(self, source_ref, *, render_values=None,
    /// message_type='notification', subtype_xmlid=False, subtype_id=False,
    /// **kwargs)` (mail_thread.py:2752): post a message on each record of
    /// self, using a view to render the body using QWeb.
    ///
    /// Default values
    /// * subtype_id: if not given, fallback on ``note`` to be consistent with
    ///   what message_post does;
    ///
    /// :return: posted mail.message records
    pub async fn message_post_with_source(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let source_ref: Value = p.get("source_ref", Value::Null)?;
        let render_values_value: Value = p.get("render_values", Value::Null)?;
        let message_type: String = p.get("message_type", "notification".to_string())?;
        let subtype_xmlid: Value = p.get("subtype_xmlid", Value::Bool(false))?;
        let mut subtype_id: Value = p.get("subtype_id", Value::Bool(false))?;
        let (_rest_args, kwargs) = p.remaining();

        let (template, view) = source_from_ref(recs, &source_ref).await?;
        let (render_values, kwargs) =
            updated_rendering_parameters(recs, &source_ref, &template, &view, &render_values_value, kwargs).await?;

        // preliminary value safety check
        recs
            .call(
                "_raise_for_invalid_parameters",
                &[Value::from_vec(kwargs.keys().map(|key| v!(key.as_str())).collect::<Vec<_>>())],
                &vals! {"forbidden_names": v!([
                    "body", "composition_mode", "incoming_email_cc", "incoming_email_to",
                    "model", "res_id", "outgoing_email_to", "values",
                ])},
            )
            .await?;

        // with a view, render bodies in batch (template is managed by composer)
        let bodies = if view.is_truthy() {
            render_template_qweb_view(recs, &view, &render_values).await?
        } else {
            Object::new()
        };

        // Prepare composer values for creation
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

        let mut messages_all_ids: Vec<i64> = Vec::new();
        // message_post (aka no template) does not support batch
        let subsets: Vec<Records> = if template.is_truthy() {
            vec![recs.clone()]
        } else {
            recs.iter().collect()
        };
        for subset in subsets {
            if template.is_truthy() {
                let composer_ctx = vals! {
                    "default_composition_mode": "comment",
                    "default_model": recs.model_name(),
                    "default_res_ids": rec_ids_value(&subset)?,
                    "default_template_id": db_ids_of_value(&template).first().map_or(Value::Bool(false), |id| Value::Int(*id)),
                };
                let mut composer_values = vals! {
                    "message_type": message_type.as_str(),
                    "subtype_id": subtype_id.clone(),
                };
                for (key, value) in &kwargs {
                    composer_values.insert(key.clone(), value.clone());
                }
                let composer = recs
                    .env()
                    .model("mail.compose.message")
                    .with_context(composer_ctx)
                    .create(vec![composer_values])
                    .await?;
                let sent = ret_value(
                    composer.call("_action_send_mail", &[], &Object::new()).await?,
                    "mail.compose.message._action_send_mail",
                )?;
                let sent_items = sent
                    .as_slice()
                    .ok_or_else(|| OdooError::internal("_action_send_mail should return (mails, messages)"))?
                    .to_vec();
                messages_all_ids.extend(db_ids_of_value(sent_items.get(1).unwrap_or(&Value::Bool(false))));
            } else {
                let posted = subset
                    .call(
                        "message_post",
                        &[],
                        &vals! {
                            "body": bodies
                                .get(&db_id(&subset.id()?)?.to_string())
                                .cloned()
                                .unwrap_or(Value::Bool(false)),
                            "message_type": message_type.as_str(),
                            "subtype_id": subtype_id.clone(),
                        },
                    )
                    .await?;
                match posted {
                    Ret::Records(messages) => messages_all_ids.extend(messages.int_ids()?),
                    Ret::Value(value) => messages_all_ids.extend(db_ids_of_value(&value)),
                    Ret::None => {}
                }
            }
        }
        Ok(Ret::Records(recs.env().model("mail.message").browse(
            messages_all_ids.into_iter().map(Id::Db).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `message_notify(self, *, body='', subject=False, author_id=None,
    /// email_from=None, model=False, res_id=False, subtype_xmlid=None,
    /// subtype_id=False, partner_ids=False, attachments=None,
    /// attachment_ids=None, **kwargs)` (mail_thread.py:2843): shortcut allowing
    /// to notify partners of messages that should not be displayed on a
    /// document. It pushes notifications on inbox or by email depending on the
    /// user configuration, like other notifications.
    ///
    /// Default values
    /// * subtype_id: if not given, fallback on ``note`` to be consistent with
    ///   what message_post does;
    ///
    /// :return: posted mail.message records
    pub async fn message_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let body: Value = p.get("body", v!(""))?;
        let subject: Value = p.get("subject", Value::Bool(false))?;
        let author_id: Value = p.get("author_id", Value::Null)?;
        let email_from: Value = p.get("email_from", Value::Null)?;
        let model_value: Value = p.get("model", Value::Bool(false))?;
        let res_id_value: Value = p.get("res_id", Value::Bool(false))?;
        let subtype_xmlid: Value = p.get("subtype_xmlid", Value::Null)?;
        let mut subtype_id: Value = p.get("subtype_id", Value::Bool(false))?;
        let partner_ids_value: Value = p.get("partner_ids", Value::Bool(false))?;
        let attachments: Value = p.get("attachments", Value::Null)?;
        let attachment_ids_value: Value = p.get("attachment_ids", Value::Null)?;
        let (_rest_args, kwargs) = p.remaining();

        if !recs.is_empty() {
            recs.ensure_one()?;
        }
        if !partner_ids_value.is_truthy() {
            logger().warning("Message notify called without recipient_ids, skipping".to_string());
            return Ok(Ret::Records(recs.env().model("mail.message")));
        }

        // preliminary value safety check
        recs
            .call(
                "_raise_for_invalid_parameters",
                &[Value::from_vec(kwargs.keys().map(|key| v!(key.as_str())).collect::<Vec<_>>())],
                &vals! {"forbidden_names": v!([
                    "incoming_email_cc", "incoming_email_to", "message_id",
                    "message_type", "outgoing_email_to", "parent_id",
                ])},
            )
            .await?;
        if attachments.is_truthy() {
            // attachments should be a list (or tuples) of 3-elements list (or tuple)
            let valid = attachments
                .as_slice()
                .unwrap_or_default()
                .iter()
                .all(|attachment| matches!(attachment.as_slice(), Some(items) if items.len() == 3 || items.len() == 2));
            if !valid {
                return Err(OdooError::user(format!(
                    "Notification should receive attachments as a list of list or tuples (received {})",
                    attachment_ids_value.py_repr(),
                )));
            }
        }
        if attachment_ids_value.is_truthy()
            && attachment_ids_value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .any(|aid| aid.as_i64().is_none())
        {
            return Err(OdooError::user(format!(
                "Notification should receive attachments records as a list of IDs (received {})",
                attachment_ids_value.py_repr(),
            )));
        }
        let partner_ids: Vec<i64> = partner_ids_value
            .as_slice()
            .unwrap_or_default()
            .iter()
            .map(|pid| {
                pid.as_i64()
                    .ok_or_else(|| OdooError::user(format!(
                        "Notification should receive partners given as a list of IDs (received {})",
                        partner_ids_value.py_repr(),
                    )))
            })
            .collect::<OdooResult<Vec<_>>>()?;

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
        // consider users mentionning themselves should receive notifications
        notif_kwargs
            .entry("notify_author_mention".to_string())
            .or_insert(v!(true));

        // author_id, email_from = self._message_compute_author(author_id, email_from)
        let computed = ret_value(
            recs.call("_message_compute_author", &[author_id.clone(), email_from.clone()], &Object::new()).await?,
            "_message_compute_author",
        )?;
        let computed = computed
            .as_slice()
            .ok_or_else(|| OdooError::internal("_message_compute_author should return (author_id, email_from)"))?
            .to_vec();
        let author_id = computed.first().cloned().unwrap_or(Value::Bool(false));
        let email_from = computed.get(1).cloned().unwrap_or(Value::Bool(false));

        // allow to link a notification to a document that does not inherit from
        // MailThread by supporting model / res_id, but then both value should be set
        let (model, res_id) = if !model_value.is_truthy() || !res_id_value.is_truthy() {
            (Value::Bool(false), Value::Bool(false))
        } else {
            (model_value.clone(), res_id_value.clone())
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

        let mut msg_values = vals! {
            // author
            "author_id": author_id.clone(),
            "email_from": email_from.clone(),
            // document
            "model": if !recs.is_empty() { v!(recs.model_name()) } else { model.clone() },
            "res_id": if !recs.is_empty() { v!(db_id(&recs.id()?)?) } else { res_id.clone() },
            // content
            "body": super::post::escape_body(&body), // escape if text, keep if markup
            "is_internal": true,
            "message_type": "user_notification",
            "subject": subject.clone(),
            "subtype_id": subtype_id.clone(),
            // recipients
            "message_id": odoo_tools::mail::generate_tracking_message_id("message-notify"),
            "partner_ids": Value::from_vec(partner_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()),
            // notification
            "email_add_signature": true,
        };
        for (key, value) in msg_kwargs {
            msg_values.insert(key, value);
        }
        // add default-like values afterwards, to avoid useless queries
        let self_key = if !recs.is_empty() {
            db_id(&recs.id()?)?.to_string()
        } else {
            "False".to_string()
        };
        if !recs.is_empty() {
            if !msg_values.contains_key("record_alias_domain_id") {
                let alias_domains = ret_value(
                    recs.call(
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

        let new_message = match recs.call("_message_create", &[Value::from_vec([Value::Object(msg_values)])], &Object::new()).await? {
            Ret::Records(new_message) => new_message,
            _ => return Err(OdooError::internal("_message_create did not return records")),
        };
        let recs = match recs.call("_fallback_lang", &[], &Object::new()).await? {
            Ret::Records(recs) => recs,
            _ => recs.clone(),
        };
        recs.call("_notify_thread", &[rec_ids_value(&new_message)?], &notif_kwargs).await?;
        Ok(Ret::Records(new_message))
    }
}

method! {
    /// `_message_log_with_view(self, view_ref, render_values=None,
    /// message_type='notification', **kwargs)` (mail_thread.py:2980): log a
    /// message on each record of self, using a view to render the body using
    /// QWeb.
    ///
    /// :param str/int/record view_ref: source QWeb template. It should be an
    ///   XmlID allowing to fetch an ``ir.ui.view``, or an ID of a view or an
    ///   ``ir.ui.view`` record (crosses the `Value` boundary as its ids);
    /// :param dict render_values: additional rendering values for qweb context;
    /// :param str message_type: one of 'notification' or 'comment';
    /// :param kwargs: additional values propagated to ``_message_log``;
    ///
    /// :return: posted mail.message records (as sudo)
    pub async fn _message_log_with_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_ref: Value = p.get("view_ref", Value::Null)?;
        let render_values_value: Value = p.get("render_values", Value::Null)?;
        let message_type: String = p.get("message_type", "notification".to_string())?;
        let (_rest_args, kwargs) = p.remaining();

        recs
            .call(
                "_raise_for_invalid_parameters",
                &[Value::from_vec(kwargs.keys().map(|key| v!(key.as_str())).collect::<Vec<_>>())],
                &vals! {"forbidden_names": v!([
                    "body", "bodies", "incoming_email_cc", "incoming_email_to", "outgoing_email_to",
                ])},
            )
            .await?;
        let (_template, view) = source_from_ref(recs, &view_ref).await?;
        // render_values, kwargs = self._get_message_parameters_updated_for_rendering(...)
        let (render_values, kwargs) =
            updated_rendering_parameters(recs, &view_ref, &Value::Bool(false), &view, &render_values_value, kwargs)
                .await?;

        // with a view, render bodies in batch (template is managed by composer)
        let bodies = render_template_qweb_view(recs, &view, &render_values).await?;

        // TDE NOTE: check for improved batch post with view
        // `return self._message_log_batch(bodies=bodies, message_type=message_type, **kwargs)`
        // — `_message_log_batch` is defined after line 3041 (unit
        // mail-mdl-mail_thread_4) and dispatches through the registry
        let mut batch_kwargs = vals! {
            "bodies": Value::Object(bodies),
            "message_type": message_type.as_str(),
        };
        for (key, value) in &kwargs {
            batch_kwargs.insert(key.clone(), value.clone());
        }
        recs.call("_message_log_batch", &[], &batch_kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_message_log(self, *, body='', subject=False, author_id=None,
    /// email_from=None, message_type='notification', partner_ids=False,
    /// attachment_ids=False, tracking_values=False, **kwargs)`
    /// (mail_thread.py:3021): shortcut allowing to post note on a document.
    /// See ``_message_log_batch`` for more details.
    pub async fn _message_log(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let body: Value = p.get("body", v!(""))?;
        let subject: Value = p.get("subject", Value::Bool(false))?;
        let author_id: Value = p.get("author_id", Value::Null)?;
        let email_from: Value = p.get("email_from", Value::Null)?;
        let message_type: String = p.get("message_type", "notification".to_string())?;
        let partner_ids: Value = p.get("partner_ids", Value::Bool(false))?;
        let attachment_ids: Value = p.get("attachment_ids", Value::Bool(false))?;
        let tracking_values: Value = p.get("tracking_values", Value::Bool(false))?;
        let (_rest_args, kwargs) = p.remaining();

        recs.ensure_one()?;
        let self_key = db_id(&recs.id()?)?.to_string();

        // `self._message_log_batch({self.id: body}, ...)` — the per-record
        // dicts are keyed by the record id; `_message_log_batch` is defined
        // after line 3041 (unit mail-mdl-mail_thread_4) and is called
        // dynamically, so the call site below carries every parameter
        let mut bodies = Object::new();
        bodies.insert(self_key.clone(), body);
        let mut partner_ids_map = Object::new();
        partner_ids_map.insert(self_key.clone(), partner_ids);
        let mut attachment_ids_map = Object::new();
        attachment_ids_map.insert(self_key.clone(), attachment_ids);
        let mut tracking_values_map = Object::new();
        tracking_values_map.insert(self_key, tracking_values);
        let mut batch_kwargs = vals! {
            "bodies": Value::Object(bodies),
            "subject": subject,
            "author_id": author_id,
            "email_from": email_from,
            "message_type": message_type.as_str(),
            "partner_ids": Value::Object(partner_ids_map),
            "attachment_ids": Value::Object(attachment_ids_map),
            "tracking_values": Value::Object(tracking_values_map),
        };
        for (key, value) in &kwargs {
            batch_kwargs.insert(key.clone(), value.clone());
        }
        recs.call("_message_log_batch", &[], &batch_kwargs).await?;
        Ok(Ret::None)
    }
}
