//! The web push notifications of `mail.thread` (`mail_thread.py:4153-4308`):
//! the dispatch to the devices, the vapid parameters, the direct-send / queue
//! fork of `_web_push_send_notification` and the payload preparation.
//!
//! The `mail.push.device` / `mail.push` recordsets travel as their ids; the
//! direct-send branch needs `mail.tools.web_push.push_to_end_point` and an
//! HTTP client (`requests.Session`), which no unit owns yet — the honest seam
//! is in the body.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, db_ids_of_value, id_value, json_dumps, message_of_value, rec_ids_value, ret_value};

/// `MAX_DIRECT_PUSH = 5` (mail_thread.py:64): the local copy of the module
/// constant the mail_thread unit keeps as `MAX_DIRECT_PUSH` (unit crates
/// cannot name each other; the integrator deduplicates).
const MAX_DIRECT_PUSH: usize = 5;

method! {
    /// `_notify_thread_by_web_push(self, message, recipients_data, **kwargs)`
    /// (mail_thread.py:4153): method to send cloud notifications for every
    /// mention of a partner and every direct message. We have to take into
    /// account the risk of duplicated notifications in case of a mention in a
    /// channel of `chat` type.
    ///
    /// :param message: ``mail.message`` record to notify (its ids across the
    ///   dynamic-call boundary);
    /// :param recipients_data: list of recipients data based on <res.partner>
    ///   records formatted like a list of dicts containing information. See
    ///   ``MailThread._notify_get_recipients()``;
    pub async fn _notify_thread_by_web_push(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        let (_, notify_kwargs) = p.remaining();
        // partner_ids = self._notify_get_recipients_for_extra_notifications(message, recipients_data)
        // (mail_thread.py:4614, the mail-mdl-mail_thread_5 unit)
        let partner_ids = ret_value(
            recs.call("_notify_get_recipients_for_extra_notifications", &[message_value.clone(), recipients_data], &Object::new()).await?,
            "_notify_get_recipients_for_extra_notifications",
        )?;
        // devices, private_key, public_key = self._web_push_get_partners_parameters(partner_ids)
        // — the devices travel as their ids in the returned triple
        let params = ret_value(
            recs.call("_web_push_get_partners_parameters", &[partner_ids], &Object::new()).await?,
            "_web_push_get_partners_parameters",
        )?;
        let params_items = params.as_slice().ok_or_else(|| {
            OdooError::internal("_web_push_get_partners_parameters did not return a (devices, private_key, public_key) triple")
        })?;
        let devices_value = params_items.first().cloned().unwrap_or(Value::Bool(false));
        let private_key = params_items.get(1).cloned().unwrap_or(Value::Null);
        let public_key = params_items.get(2).cloned().unwrap_or(Value::Null);
        let devices = recs
            .env()
            .model("mail.push.device")
            .browse(db_ids_of_value(&devices_value).into_iter().map(Id::Db).collect::<Vec<_>>());
        if devices.is_empty() {
            return Ok(Ret::None);
        }
        let payload = ret_value(
            recs.call(
                "_notify_by_web_push_prepare_payload",
                &[message_value.clone()],
                &vals! {"force_record_name": notify_kwargs.get("force_record_name").cloned().unwrap_or(Value::Bool(false))},
            )
            .await?,
            "_notify_by_web_push_prepare_payload",
        )?;
        let payload =
            ret_value(recs.call("_web_push_truncate_payload", &[payload], &Object::new()).await?, "_web_push_truncate_payload")?;
        recs
            .call(
                "_web_push_send_notification",
                &[devices_value, private_key, public_key],
                &vals! {"payload": payload},
            )
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_web_push_get_partners_parameters(self, partner_ids)`
    /// (mail_thread.py:4174).
    ///
    /// :param partner_ids: IDs of the res.partners
    /// :returns: the `mail.push.device` records (their ids across the
    ///   dynamic-call boundary), the vapid private key and the vapid public
    ///   key (`null` like the Python `None`s)
    pub async fn _web_push_get_partners_parameters(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Value = p.get("partner_ids", Value::Null)?;
        p.done()?;
        let devices_su = recs.env().model("mail.push.device").sudo(true);
        let empty = || Value::Tuple(vec![Value::Bool(false), Value::Null, Value::Null]);
        if !partner_ids.is_truthy() {
            return Ok(Ret::Value(empty()));
        }
        let vapid_private_key = ret_value(
            recs.env()
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("mail.web_push_vapid_private_key")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?
        .to_string();
        let vapid_public_key = ret_value(
            recs.env()
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("mail.web_push_vapid_public_key")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?
        .to_string();
        if vapid_private_key.is_empty() || vapid_public_key.is_empty() {
            return Ok(Ret::Value(empty()));
        }
        let devices = devices_su
            .search(&v!([v!(["partner_id", "in", partner_ids.clone()])]), 0, None, None)
            .await?;
        Ok(Ret::Value(Value::Tuple(vec![
            rec_ids_value(&devices)?,
            v!(vapid_private_key),
            v!(vapid_public_key),
        ])))
    }
}

method! {
    /// `_web_push_send_notification(self, devices, private_key, public_key,
    /// payload_by_lang=None, payload=None, force_direct_send=False)`
    /// (mail_thread.py:4188): send a push notification to the given devices.
    ///
    /// :param devices: the `mail.push.device` records (their ids across the
    ///   dynamic-call boundary);
    /// :param payload: JSON serializable dict following the notification API
    ///   specs (https://notifications.spec.whatwg.org/#api)
    /// :param payload_by_lang: a dict mapping payload by lang, either this or
    ///   payload must be provided
    /// :param force_direct_send: push to the endpoints from the current
    ///   request instead of queuing ``mail.push`` records for the cron once
    ///   more than ``MAX_DIRECT_PUSH`` devices are targeted. Endpoints are
    ///   then contacted one after the other, hence only for notifications
    ///   that cannot wait for the cron (e.g. an incoming call) and on few
    ///   devices.
    pub async fn _web_push_send_notification(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let devices_value: Value = p.get("devices", Value::Null)?;
        let _private_key: Value = p.get("private_key", Value::Null)?;
        let _public_key: Value = p.get("public_key", Value::Null)?;
        let payload_by_lang: Option<Value> = p.opt("payload_by_lang")?;
        let payload: Value = p.get("payload", Value::Null)?;
        let force_direct_send: bool = p.get("force_direct_send", false)?;
        p.done()?;
        let devices =
            recs.env().model("mail.push.device").browse(db_ids_of_value(&devices_value).into_iter().map(Id::Db).collect::<Vec<_>>());
        if devices.len() < MAX_DIRECT_PUSH || force_direct_send {
            // The Python branch contacts every endpoint with
            // mail.tools.web_push.push_to_end_point through a
            // requests.Session, unlinks the DeviceUnreachableError devices and
            // logs the other failures:
            //   for device in devices:
            //       try: push_to_end_point(base_url=self.get_base_url(),
            //           device={'id': ..., 'endpoint': ..., 'keys': ...},
            //           payload=json.dumps(...), vapid_private_key=...,
            //           vapid_public_key=..., session=session)
            //       except DeviceUnreachableError: devices_to_unlink.add(device.id)
            //       except Exception as e: _logger.error(...)
            todo!(
                "TODO(port): mail_thread.py:4199-4225 needs mail.tools.web_push::push_to_end_point and an HTTP client (requests.Session; the mail tools unit owns web push)"
            );
        } else {
            let mut push_values: Vec<Value> = Vec::new();
            for device in devices.iter() {
                let lang = device.recs("partner_id").await?.get("lang").await?;
                let device_payload = pick_payload(payload_by_lang.as_ref(), &payload, &lang);
                push_values.push(v!({
                    "mail_push_device_id": Value::Int(db_id(&device.id()?)?),
                    "payload": json_dumps(&device_payload),
                }));
            }
            recs.env().model("mail.push").sudo(true).call("create", &[Value::from_vec(push_values)], &Object::new()).await?;
            // self.env.ref('mail.ir_cron_web_push_notification')._trigger() —
            // a missing xmlid gives an empty recordset, whose _trigger is a
            // no-op
            if let Some(cron) = recs.env().ref_("mail.ir_cron_web_push_notification", false).await? {
                cron.call("_trigger", &[], &Object::new()).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// `payload_by_lang and payload_by_lang[device.partner_id.lang] or payload`:
/// the Python and/or chain (a falsy per-lang payload falls back on the plain
/// payload).
fn pick_payload(payload_by_lang: Option<&Value>, payload: &Value, lang: &Value) -> Value {
    if let Some(by_lang) = payload_by_lang.filter(|value| value.is_truthy()) {
        if let Some(per_lang) = by_lang.as_object().and_then(|obj| lang.as_str().and_then(|code| obj.get(code))) {
            if per_lang.is_truthy() {
                return per_lang.clone();
            }
        }
    }
    payload.clone()
}

/// `get_attachment_label(attachment)` of `_notify_by_web_push_prepare_payload`:
/// `self.env._("Voice Message") if attachment.voice_ids else attachment.name`.
async fn attachment_label(attachment: &Records) -> OdooResult<String> {
    let voice_ids = attachment.get("voice_ids").await?;
    if voice_ids.is_truthy() {
        Ok("Voice Message".to_string())
    } else {
        Ok(attachment.get("name").await?.to_string())
    }
}

method! {
    /// `_notify_by_web_push_prepare_payload(self, message,
    /// force_record_name=False)` (mail_thread.py:4234): returns dictionary
    /// containing message information for a browser device. This info will be
    /// delivered to a browser device via its recorded endpoint.
    /// REM: It is having a limit of 4000 bytes (4kb)
    ///
    /// :param force_record_name: record_name to use instead of being related
    ///   record's display_name;
    pub async fn _notify_by_web_push_prepare_payload(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let force_record_name: Value = p.get("force_record_name", Value::Bool(false))?;
        p.done()?;
        let message = message_of_value(recs, &message_value);

        let mut title = if force_record_name.is_truthy() {
            force_record_name.to_string()
        } else {
            message.get("record_name").await?.to_string()
        };
        let mut body = message.get("body").await?.to_string();
        if message.get("message_type").await?.to_string() == "tracking" {
            body = format!("\n{}\n{}", message.recs("subtype_id").await?.get("description").await?.to_string(), body);
        }

        let icon;
        let author_id = message.recs("author_id").await?;
        if !author_id.is_empty() {
            title = format!("{}: {}", author_id.get("name").await?.to_string(), title);
            icon = format!("/web/image/res.partner/{}/avatar_128", db_id(&author_id.id()?)?);
        } else {
            icon = "/web/static/img/odoo-icon-192x192.png".to_string();
        }
        if odoo_tools::mail::is_html_empty(Some(&body)) {
            // sudo - mail.poll: accessing polls of a message we just posted is
            // acceptable.
            let ended_poll = message.sudo(true).recs("ended_poll_ids").await?;
            let started_poll = message.sudo(true).recs("started_poll_ids").await?;
            if !ended_poll.is_empty() {
                let winning_option = ended_poll.recs("winning_option_id").await?;
                let poll_author = ended_poll.recs("start_message_id").await?.recs("author_id").await?;
                if !winning_option.is_empty() {
                    body = format!(
                        "{}'s poll \"{}\" has closed. Winning answer: \"{}\".",
                        poll_author.get("name").await?.to_string(),
                        ended_poll.get("poll_question").await?.to_string(),
                        winning_option.get("option_label").await?.to_string(),
                    );
                } else {
                    body = format!(
                        "{}'s poll \"{}\" has closed.",
                        poll_author.get("name").await?.to_string(),
                        ended_poll.get("poll_question").await?.to_string(),
                    );
                }
            } else if !started_poll.is_empty() {
                body = format!(
                    "{} started a poll: \"{}\".",
                    author_id.get("name").await?.to_string(),
                    started_poll.get("poll_question").await?.to_string(),
                );
            } else {
                let attachments = message.recs("attachment_ids").await?;
                if !attachments.is_empty() {
                    let total_attachments = attachments.len();
                    // sudo: ir.attachment - access voice_ids linked to an
                    // attachment, if present.
                    let attachments = attachments.sudo(true);
                    let first = attachments.at(0)?;
                    if total_attachments == 1 {
                        body = attachment_label(&first).await?;
                    } else if total_attachments == 2 {
                        let second = attachments.at(1)?;
                        body = format!("{} and {}", attachment_label(&first).await?, attachment_label(&second).await?);
                    } else {
                        body = format!(
                            "{} and {} other attachments",
                            attachment_label(&first).await?,
                            total_attachments - 1,
                        );
                    }
                }
            }
        }

        let message_model = message.get("model").await?;
        let message_res_id = message.get("res_id").await?;
        Ok(Ret::Value(v!({
            "title": title,
            "options": v!({
                "body": odoo_tools::mail::html2plaintext(Some(&body), None, false),
                "icon": icon,
                "data": v!({
                    "message_id": id_value(&message)?,
                    "model": if message_model.is_truthy() { message_model } else { v!("") },
                    "res_id": if message_res_id.is_truthy() { message_res_id } else { v!("") },
                }),
            }),
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pick_payload_andor_chain() {
        // `payload_by_lang and payload_by_lang[lang] or payload`
        let payload = v!("plain");
        let by_lang = v!({"en_US": "english", "fr_FR": false});
        // a truthy per-lang payload wins
        assert_eq!(pick_payload(Some(&by_lang), &payload, &v!("en_US")), v!("english"));
        // a falsy per-lang payload falls back on the plain payload
        assert_eq!(pick_payload(Some(&by_lang), &payload, &v!("fr_FR")), v!("plain"));
        // a missing lang falls back too (the Python code would KeyError)
        assert_eq!(pick_payload(Some(&by_lang), &payload, &v!("de_DE")), v!("plain"));
        // a falsy payload_by_lang is skipped
        assert_eq!(pick_payload(Some(&v!(false)), &payload, &v!("en_US")), v!("plain"));
        assert_eq!(pick_payload(None, &payload, &v!("en_US")), v!("plain"));
    }

    #[test]
    fn test_max_direct_push_constant() {
        // the local copy of MAX_DIRECT_PUSH (mail_thread.py:64)
        assert_eq!(MAX_DIRECT_PUSH, 5);
    }
}
