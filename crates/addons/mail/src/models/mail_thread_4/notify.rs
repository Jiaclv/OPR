//! The notification API of `mail.thread` (`mail_thread.py:3452-3890`): the
//! cancel-by-type entry points, `_notify_thread` (the recipients computation,
//! the scheduling fork and the inbox / email / web-push dispatch), the inbox
//! notifications, the email sending loop and the classified-recipients
//! iterator.
//!
//! The `message` recordset travels through the dynamic calls as its ids (the
//! convention of the mail-mdl-mail_thread_2 unit); `recipients_data` is the
//! list of dicts `_notify_get_recipients` documents. The bus updates of the
//! inbox branch need `mail.tools.discuss.Store`, which has no Rust port yet
//! (the honest seams are in the bodies).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

use super::shared::{id_value, json_dumps, message_of_value, ret_records, ret_value};

method! {
    /// `_notify_cancel_by_type_generic(self, notification_type)`
    /// (mail_thread.py:3456): standard implementation for canceling
    /// notifications by type that cancels notifications
    ///
    /// * in 'bounce' and 'exception' status
    /// * of the current user
    /// * of the given type
    /// * for mail_message related to the model implemented by this class
    ///
    /// It also sends bus notifications to update status of notifications in
    /// the web client.
    pub async fn _notify_cancel_by_type_generic(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let notification_type: String = p.get("notification_type", String::new())?;
        p.done()?;
        let author_id = id_value(&recs.env().user().recs("partner_id").await?)?;
        recs.env().cr().execute_named(
            r#"
                    SELECT notif.id, msg.id
                      FROM mail_notification notif
                      JOIN mail_message msg ON notif.mail_message_id = msg.id
                      WHERE notif.notification_type = %(notification_type)s
                      AND notif.author_id = %(author_id)s
                      AND notif.notification_status IN ('bounce', 'exception')
                      AND msg.model = %(model_name)s
                "#,
            &vals! {
                "model_name": recs.model_name(),
                "author_id": author_id,
                "notification_type": notification_type,
            },
        )
        .await?;
        let records = recs.env().cr().fetchall().await?;
        if !records.is_empty() {
            // notif_ids, msg_ids = zip(*records); msg_ids = list(set(msg_ids))
            let mut notif_ids: Vec<Value> = Vec::new();
            let mut msg_ids: Vec<Value> = Vec::new();
            for row in &records {
                notif_ids.push(row.first().cloned().unwrap_or(Value::Null));
                let msg_id = row.get(1).cloned().unwrap_or(Value::Null);
                if !msg_ids.contains(&msg_id) {
                    msg_ids.push(msg_id);
                }
            }
            if !notif_ids.is_empty() {
                let ids: Vec<Id> = notif_ids.iter().filter_map(Value::as_i64).map(Id::Db).collect();
                recs.env()
                    .model("mail.notification")
                    .browse(ids)
                    .sudo(true)
                    .call("write", &[v!({"notification_status": "canceled"})], &Object::new())
                    .await?;
            }
            if !msg_ids.is_empty() {
                let ids: Vec<Id> = msg_ids.iter().filter_map(Value::as_i64).map(Id::Db).collect();
                recs.env().model("mail.message").browse(ids).call("_notify_message_notification_update", &[], &Object::new()).await?;
            }
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `notify_cancel_by_type(self, notification_type)` (mail_thread.py:3485),
    /// ``@api.model``: subclasses must call this method and then
    ///
    /// * either call the standard implementation _notify_cancel_by_type_generic
    /// * or implements their own logic
    pub async fn notify_cancel_by_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let notification_type: String = p.get("notification_type", String::new())?;
        p.done()?;
        let is_internal = ret_value(
            recs.env().user().call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?
        .is_truthy();
        if !is_internal {
            return Err(OdooError::access("Access Denied"));
        }
        recs.browse(()).check_access("read").await?;

        if notification_type == "email" {
            recs.call("_notify_cancel_by_type_generic", &[v!("email")], &Object::new()).await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_notify_thread(self, message, **kwargs)` (mail_thread.py:3498): main
    /// notification method. This method basically does two things
    ///
    /// * call ``_notify_get_recipients`` that computes recipients to notify
    ///   based on message record or message creation values if given (to
    ///   optimize performance if we already have data computed);
    /// * performs the notification process by calling the various
    ///   notification methods implemented;
    ///
    /// :param message: <mail.message> record being notified (its ids across
    ///   the dynamic-call boundary).
    ///
    /// Kwargs allow to pass various parameters that are given to sub
    /// notification methods. See those methods for more details about
    /// supported parameters. Specific kwargs used in this method:
    ///
    /// * ``scheduled_date``: delay notification sending if set in the future.
    ///   This is done using the ``mail.message.schedule`` intermediate model;
    ///
    /// :return: recipients data (see ``MailThread._notify_get_recipients()``)
    pub async fn _notify_thread(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let (_, mut notify_kwargs) = p.remaining();
        let message = message_of_value(recs, &message_value);
        // add lang to context immediately since it will be useful in various
        // rendering later
        let recs = ret_records(recs.call("_fallback_lang", &[], &Object::new()).await?, "_fallback_lang")?;
        let valid_names = ret_value(
            recs.call("_get_notify_valid_parameters", &[], &Object::new()).await?,
            "_get_notify_valid_parameters",
        )?;
        let kwarg_names: Vec<Value> =
            notify_kwargs.keys().map(|key| Value::from(key.as_str())).collect();
        recs
            .call(
                "_raise_for_invalid_parameters",
                &[Value::from_vec(kwarg_names)],
                &vals! {"restricting_names": valid_names},
            )
            .await?;

        // recipients_data = self._notify_get_recipients(message, **kwargs) —
        // a fresh dict at the callee, so the pops of _notify_get_recipients
        // (skip_existing) do not touch ours
        let recipients_data = ret_value(
            recs.call("_notify_get_recipients", &[message_value.clone()], &notify_kwargs.clone()).await?,
            "_notify_get_recipients",
        )?;
        // cache data fetched by manual query to avoid extra queries when
        // reading user.partner_id:
        //   uid2pid = {r['uid']: r['id'] for r in recipients_data if r['id'] and r['uid']}
        let mut uid2pid: Vec<(i64, i64)> = Vec::new();
        for r in recipients_data.as_slice().unwrap_or_default() {
            let Some(obj) = r.as_object() else { continue };
            let id = obj.get("id").and_then(Value::as_i64).filter(|id| *id != 0);
            let uid = obj.get("uid").and_then(Value::as_i64).filter(|uid| *uid != 0);
            if let (Some(id), Some(uid)) = (id, uid) {
                match uid2pid.iter_mut().find(|(known, _)| *known == uid) {
                    Some(entry) => entry.1 = id,
                    None => uid2pid.push((uid, id)),
                }
            }
        }
        let users =
            recs.env().model("res.users").browse(uid2pid.iter().map(|(uid, _)| Id::Db(*uid)).collect::<Vec<_>>());
        // users._fields['partner_id']._insert_cache(users, uid2pid.values())
        let field = users.class().get_field("partner_id")?.clone();
        users
            .env()
            .cache()
            .update(&users, &field, uid2pid.iter().map(|(_, pid)| Value::Int(*pid)).collect(), false)
            .await?;

        // check for automated content (OOO), before shortcutting if no
        // recipients as OOO may include more people (parent message author,
        // responsible)
        recs
            .call(
                "_notify_thread_with_out_of_office",
                &[message_value.clone(), recipients_data.clone()],
                &notify_kwargs.clone(),
            )
            .await?;

        if recipients_data.as_slice().unwrap_or_default().is_empty() {
            return Ok(Ret::Value(recipients_data));
        }

        // if scheduled for later: add in queue instead of generating
        // notifications
        let scheduled_date_arg = notify_kwargs.shift_remove("scheduled_date").unwrap_or(Value::Null);
        let scheduled_date = ret_value(
            recs.call("_is_notification_scheduled", &[scheduled_date_arg], &Object::new()).await?,
            "_is_notification_scheduled",
        )?;
        if scheduled_date.is_truthy() {
            // send the message notifications at the scheduled date
            let notification_parameters = json_dumps(&Value::Object(notify_kwargs.clone()));
            recs.env()
                .model("mail.message.schedule")
                .sudo(true)
                .call(
                    "create",
                    &[v!({
                        "scheduled_datetime": scheduled_date,
                        "mail_message_id": id_value(&message)?,
                        "notification_parameters": notification_parameters,
                    })],
                    &Object::new(),
                )
                .await?;
        } else {
            // generate immediately the <mail.notification> and send the
            // <mail.mail>, <mail.push> and the <bus.bus> notifications
            recs.call("_notify_thread_by_inbox", &[message_value.clone(), recipients_data.clone()], &notify_kwargs.clone()).await?;
            recs.call("_notify_thread_by_email", &[message_value.clone(), recipients_data.clone()], &notify_kwargs.clone()).await?;
            recs.call("_notify_thread_by_web_push", &[message_value.clone(), recipients_data.clone()], &notify_kwargs.clone()).await?;
        }

        Ok(Ret::Value(recipients_data))
    }
}

method! {
    /// `_notify_thread_by_inbox(self, message, recipients_data, **kwargs)`
    /// (mail_thread.py:3556): notify recipients inbox of a message. It is
    /// done in two main steps
    ///
    /// * create inbox notifications for users;
    /// * send bus notifications;
    ///
    /// :param message: <mail.message> record being notified (its ids across
    ///   the dynamic-call boundary).
    /// :param recipients_data: list of recipients data based on <res.partner>
    ///   records formatted like a list of dicts containing information. See
    ///   ``MailThread._notify_get_recipients()``;
    pub async fn _notify_thread_by_inbox(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        let (_, _notify_kwargs) = p.remaining();
        let message = message_of_value(recs, &message_value);
        // inbox_pids_uids = sorted([(r["id"], r["uid"]) for r in
        // recipients_data if r["id"] and r["notif"] == "inbox"])
        let mut inbox_pids_uids: Vec<(i64, i64)> = Vec::new();
        for r in recipients_data.as_slice().unwrap_or_default() {
            let Some(obj) = r.as_object() else { continue };
            let id = obj.get("id").and_then(Value::as_i64).filter(|id| *id != 0);
            let uid = obj.get("uid").and_then(Value::as_i64).filter(|uid| *uid != 0);
            let notif = obj.get("notif").and_then(Value::as_str);
            if let (Some(id), Some(uid)) = (id, uid) {
                if notif == Some("inbox") {
                    inbox_pids_uids.push((id, uid));
                }
            }
        }
        inbox_pids_uids.sort();
        if !inbox_pids_uids.is_empty() {
            let author_id = id_value(&message.recs("author_id").await?)?;
            let message_id = id_value(&message)?;
            let notif_create_values: Vec<Value> = inbox_pids_uids
                .iter()
                .map(|(pid, _uid)| {
                    v!({
                        "author_id": author_id.clone(),
                        "mail_message_id": message_id.clone(),
                        "notification_status": "sent",
                        "notification_type": "inbox",
                        "res_partner_id": Value::Int(*pid),
                    })
                })
                .collect();
            // sudo: mail.notification - creating notifications is the purpose
            // of notify methods
            recs.env()
                .model("mail.notification")
                .sudo(true)
                .call("create", &[Value::from_vec(notif_create_values)], &Object::new())
                .await?;
            // sudo: res.users - can read users of recipients to notify them
            // (the fetch the Python loop below reads)
            let _users = recs
                .env()
                .model("res.partner")
                .browse(inbox_pids_uids.iter().map(|(pid, _)| Id::Db(*pid)).collect::<Vec<_>>())
                .sudo(true)
                .with_context(vals! {"active_test": true})
                .recs("user_ids")
                .await?;
            // The bus notifications of the Python loop:
            //   followers = Store.LazyValue(lambda: self.env["mail.followers"]
            //       .sudo().search([...]))
            //   batch_vals = {"inbox_fields": True, "followers": followers}
            //   for user in users:
            //       store = Store(user, notification_type=..., notification_payload=...)
            //       store.add(message.with_user(user).with_context(allowed_company_ids=[]),
            //                 "_store_message_fields", fields_params=batch_vals)
            //       if modules.module.current_test: store.as_dict()
            // — the LazyValue search never runs before the seam below.
            todo!(
                "TODO(port): mail_thread.py:3591-3619 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)"
            );
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_notify_thread_by_email(self, message, recipients_data, *,
    /// mail_auto_delete=True, model_description=False,
    /// force_email_company=False, force_email_lang=False,
    /// force_record_name=False, subtitles=None, force_send=True,
    /// send_after_commit=True, **kwargs)` (mail_thread.py:3622): method to
    /// send emails notifications linked to a message.
    ///
    /// :param message: <mail.message> record being notified (its ids across
    ///   the dynamic-call boundary).
    /// :param recipients_data: list of recipients data based on <res.partner>
    ///   records formatted like a list of dicts containing information. See
    ///   ``MailThread._notify_get_recipients()``;
    ///
    /// :param bool mail_auto_delete: delete notification emails once sent;
    /// :param str model_description: description of current model, given to
    ///   avoid fetching it and easing translation support;
    /// :param force_email_company: <res.company> record used when rendering
    ///   notification layout. Otherwise computed based on current record;
    /// :param str force_email_lang: lang used when rendering content, used
    ///   notably to compute model name or translate access buttons;
    /// :param str force_record_name: record_name to use instead of being
    ///   related record's display_name;
    /// :param list subtitles: optional list set as template value
    ///   "subtitles";
    /// :param bool force_send: send emails directly instead of using queue;
    /// :param bool send_after_commit: if force_send, tells to send emails
    ///   after the transaction has been committed using a post-commit hook;
    pub async fn _notify_thread_by_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        let mail_auto_delete: bool = p.get("mail_auto_delete", true)?;
        let model_description: Value = p.get("model_description", Value::Bool(false))?;
        let force_email_company: Value = p.get("force_email_company", Value::Bool(false))?;
        let force_email_lang: Value = p.get("force_email_lang", Value::Bool(false))?;
        let force_record_name: Value = p.get("force_record_name", Value::Bool(false))?;
        let subtitles: Option<Value> = p.opt("subtitles")?;
        let mut force_send: bool = p.get("force_send", true)?;
        let send_after_commit: bool = p.get("send_after_commit", true)?;
        let (_, notify_kwargs) = p.remaining();

        // partners_data = [r for r in recipients_data if r['notif'] == 'email']
        let partners_data: Vec<Value> = recipients_data
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter(|r| {
                r.as_object().and_then(|obj| obj.get("notif")).and_then(Value::as_str) == Some("email")
            })
            .cloned()
            .collect();
        if partners_data.is_empty() {
            return Ok(Ret::Value(v!(true)));
        }

        let mut additional_values = vals! {"auto_delete": mail_auto_delete};
        if let Some(mail_headers) = notify_kwargs.get("mail_headers") {
            if mail_headers.is_truthy() {
                additional_values.insert("headers".to_string(), mail_headers.clone());
            }
        }
        let base_mail_values = ret_value(
            recs.call(
                "_notify_by_email_get_base_mail_values",
                &[message_value.clone(), Value::from_vec(partners_data.clone())],
                &vals! {"additional_values": Value::Object(additional_values)},
            )
            .await?,
            "_notify_by_email_get_base_mail_values",
        )?;
        let base_notification_values = ret_value(
            recs.call("_notify_by_email_get_base_notification_values", &[message_value.clone()], &Object::new()).await?,
            "_notify_by_email_get_base_notification_values",
        )?;

        // Clean the context to get rid of residual default_* keys that could
        // cause issues during the mail.mail creation.
        let safe_mail = recs
            .env()
            .model("mail.mail")
            .sudo(true)
            .with_context(ContextReplace(odoo_tools::misc::clean_context(recs.env().context())));
        let safe_notification = recs
            .env()
            .model("mail.notification")
            .sudo(true)
            .with_context(ContextReplace(odoo_tools::misc::clean_context(recs.env().context())));
        let mut emails = recs.env().model("mail.mail").sudo(true);

        // loop on groups (customer, portal, user, ... + model specific like
        // group_sale_salesman)
        // gen_batch_size = ... .get_int('mail.batch_size') or 50 — be sure to
        // not have 0, as otherwise no iteration is done
        let gen_batch_size = ret_value(
            recs.env().model("ir.config_parameter").sudo(true).call("get_int", &[v!("mail.batch_size")], &Object::new()).await?,
            "ir.config_parameter.get_int",
        )?
        .to_i64()
        .filter(|size| *size != 0)
        .unwrap_or(50);
        let mut notif_create_values: Vec<Value> = Vec::new();
        let groups = ret_value(
            recs.call(
                "_notify_get_classified_recipients_iterator",
                &[message_value.clone(), Value::from_vec(partners_data.clone())],
                &vals! {
                    "model_description": model_description.clone(),
                    "force_email_company": force_email_company.clone(),
                    "force_email_lang": force_email_lang.clone(),
                    "force_header": notify_kwargs.get("force_header").cloned().unwrap_or(Value::Bool(false)),
                    "force_footer": notify_kwargs.get("force_footer").cloned().unwrap_or(Value::Bool(false)),
                    "force_record_name": force_record_name.clone(),
                    "subtitles": subtitles.clone().unwrap_or(Value::Null),
                },
            )
            .await?,
            "_notify_get_classified_recipients_iterator",
        )?;
        for group_item in groups.as_slice().unwrap_or_default() {
            let items = group_item.as_slice().ok_or_else(|| {
                OdooError::internal(
                    "_notify_get_classified_recipients_iterator yields (lang, render_values, recipients_group) triples",
                )
            })?;
            let render_values = items.get(1).cloned().unwrap_or(Value::Object(Object::new()));
            let recipients_group = items.get(2).cloned().unwrap_or(Value::Object(Object::new()));
            let group_obj = Object::from_value(&recipients_group)?;
            // generate notification email content
            let mail_body = ret_value(
                recs.call(
                    "_notify_by_email_render_layout",
                    &[message_value.clone(), recipients_group.clone()],
                    &vals! {"render_values": render_values},
                )
                .await?,
                "_notify_by_email_render_layout",
            )?
            .to_string();
            let recipients_emails: Vec<String> = group_obj
                .get("recipients_emails")
                .and_then(Value::as_slice)
                .map(|items| items.iter().map(Value::to_string).collect())
                .unwrap_or_default();
            let recipients_ids: Vec<i64> = group_obj
                .get("recipients_ids")
                .and_then(Value::as_slice)
                .map(|items| items.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            let recipients_cc_ids: Vec<i64> = group_obj
                .get("recipients_cc_ids")
                .and_then(Value::as_slice)
                .map(|items| items.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            let all_recipients_ids: Vec<i64> =
                recipients_ids.iter().chain(recipients_cc_ids.iter()).copied().collect();
            let recipient_ids_set: std::collections::HashSet<i64> = recipients_ids.iter().copied().collect();
            // recipient_cc_ids_set = set(recipients_cc_ids).difference(recipient_ids_set)
            let recipient_cc_ids_set: std::collections::HashSet<i64> = recipients_cc_ids
                .iter()
                .copied()
                .filter(|rid| !recipient_ids_set.contains(rid))
                .collect();
            let mut recipients_to_emails: std::collections::HashMap<i64, Value> =
                std::collections::HashMap::new();
            for r in group_obj.get("recipients_data").and_then(Value::as_slice).unwrap_or_default() {
                let Some(obj) = r.as_object() else { continue };
                if let Some(id) = obj.get("id").and_then(Value::as_i64) {
                    recipients_to_emails.insert(id, obj.get("email_normalized").cloned().unwrap_or(Value::Null));
                }
            }

            // Only keep one recipient per email address to avoid sending the
            // exact same email to the same address in a row. Recipients not
            // in "deduplicated" list will have a canceled notification. If a
            // chunk only contains canceled notifications, no MailMail is
            // created to avoid pointless work.
            // email_to_deduplicated_recipient_id = {email: recipient_id for
            //   recipient_id, email in sorted(recipients_to_emails.items(),
            //   reverse=True) if recipient_id}
            let mut dedup_items: Vec<(i64, Value)> = recipients_to_emails
                .iter()
                .filter(|(id, _)| **id != 0)
                .map(|(id, email)| (*id, email.clone()))
                .collect();
            dedup_items.sort_by(|a, b| {
                let ka = Value::Tuple(vec![Value::Int(a.0), a.1.clone()]);
                let kb = Value::Tuple(vec![Value::Int(b.0), b.1.clone()]);
                kb.py_cmp(&ka).unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut email_to_deduplicated_recipient_id: std::collections::HashMap<String, i64> =
                std::collections::HashMap::new();
            for (id, email) in dedup_items {
                email_to_deduplicated_recipient_id.insert(email.to_string(), id);
            }
            let deduplicated_recipient_ids: std::collections::HashSet<i64> =
                email_to_deduplicated_recipient_id.values().copied().collect();

            // create MailMail for partners
            for recipients_ids_chunk in odoo_tools::misc::split_every(gen_batch_size as usize, all_recipients_ids.clone())
            {
                let deduplicated_recipient_ids_chunk: Vec<i64> = recipients_ids_chunk
                    .iter()
                    .copied()
                    .filter(|pid| deduplicated_recipient_ids.contains(pid))
                    .collect();
                let new_email = if !deduplicated_recipient_ids_chunk.is_empty() {
                    let mail_values = ret_value(
                        recs.call(
                            "_notify_by_email_get_final_mail_values",
                            &[Value::from_vec(
                                recipients_ids_chunk
                                    .iter()
                                    .copied()
                                    .filter(|rid| recipient_ids_set.contains(rid))
                                    .map(Value::Int)
                                    .collect::<Vec<_>>(),
                            ), base_mail_values.clone()],
                            &vals! {
                                "additional_values": vals! {"body_html": mail_body.clone()},
                                "recipient_cc_ids": Value::from_vec(
                                    recipients_ids_chunk
                                        .iter()
                                        .copied()
                                        .filter(|rid| recipient_cc_ids_set.contains(rid))
                                        .map(Value::Int)
                                        .collect::<Vec<_>>(),
                                ),
                            },
                        )
                        .await?,
                        "_notify_by_email_get_final_mail_values",
                    )?;
                    ret_records(safe_mail.call("create", &[mail_values], &Object::new()).await?, "mail.mail.create")?
                } else {
                    safe_mail.browse(())
                };
                // notif_create_values += [
                //     {'mail_mail_id': new_email.id, 'res_partner_id': recipient_id,
                //      'mail_email_address': recipients_to_emails.get(recipient_id),
                //      **base_notification_values} | ({'failure_type': 'mail_dup',
                //      'notification_status': 'canceled'} if recipient_id not in
                //      deduplicated_recipient_ids_chunk else {}) for recipient_id in
                //      recipients_ids_chunk]
                let new_email_id = id_value(&new_email)?;
                for recipient_id in &recipients_ids_chunk {
                    let mut values = Object::new();
                    values.insert("mail_mail_id".to_string(), new_email_id.clone());
                    values.insert("res_partner_id".to_string(), Value::Int(*recipient_id));
                    values.insert(
                        "mail_email_address".to_string(),
                        recipients_to_emails.get(recipient_id).cloned().unwrap_or(Value::Null),
                    );
                    if let Value::Object(base) = &base_notification_values {
                        for (key, value) in base {
                            values.insert(key.clone(), value.clone());
                        }
                    }
                    if !deduplicated_recipient_ids_chunk.contains(recipient_id) {
                        values.insert("failure_type".to_string(), v!("mail_dup"));
                        values.insert("notification_status".to_string(), v!("canceled"));
                    }
                    notif_create_values.push(Value::Object(values));
                }
                // emails += new_email
                emails = emails.concat_one(&new_email)?;
            }
            // create MailMail for email-only recipients
            if !recipients_emails.is_empty() {
                // deduplicated_email_addresses = OrderedSet(recipients_emails) -
                // email_to_deduplicated_recipient_id.keys()
                let mut deduplicated_email_addresses: Vec<String> = Vec::new();
                for email in &recipients_emails {
                    if !email_to_deduplicated_recipient_id.contains_key(email)
                        && !deduplicated_email_addresses.contains(email)
                    {
                        deduplicated_email_addresses.push(email.clone());
                    }
                }
                let new_email = if !deduplicated_email_addresses.is_empty() {
                    let mail_values = ret_value(
                        recs.call(
                            "_notify_by_email_get_final_mail_values",
                            &[v!([]), base_mail_values.clone()],
                            &vals! {"additional_values": vals! {"body_html": mail_body.clone()}},
                        )
                        .await?,
                        "_notify_by_email_get_final_mail_values",
                    )?;
                    let mut mail_values_obj = Object::from_value(&mail_values)?;
                    mail_values_obj
                        .insert("email_to".to_string(), v!(deduplicated_email_addresses.join(",")));
                    ret_records(
                        safe_mail.call("create", &[Value::Object(mail_values_obj)], &Object::new()).await?,
                        "mail.mail.create",
                    )?
                } else {
                    safe_mail.browse(())
                };
                let new_email_id = id_value(&new_email)?;
                let mut new_notif_create_values: Vec<Object> = recipients_emails
                    .iter()
                    .map(|email| {
                        let mut values = Object::new();
                        values.insert("mail_email_address".to_string(), v!(email));
                        values.insert("mail_mail_id".to_string(), new_email_id.clone());
                        if let Value::Object(base) = &base_notification_values {
                            for (key, value) in base {
                                values.insert(key.clone(), value.clone());
                            }
                        }
                        values
                    })
                    .collect();
                // mark all but the first occurrence of a given normalized
                // email as cancelled (duplicate)
                let mut success_notif_emails: std::collections::HashSet<String> =
                    email_to_deduplicated_recipient_id.keys().cloned().collect();
                for notif in &mut new_notif_create_values {
                    let email = notif.get("mail_email_address").map(Value::to_string).unwrap_or_default();
                    if !success_notif_emails.contains(&email) {
                        success_notif_emails.insert(email);
                    } else {
                        notif.insert("notification_status".to_string(), v!("canceled"));
                        notif.insert("failure_type".to_string(), v!("mail_dup"));
                    }
                }
                notif_create_values
                    .extend(new_notif_create_values.into_iter().map(Value::Object));
                emails = emails.concat_one(&new_email)?;
            }
        }

        if !notif_create_values.is_empty() {
            safe_notification.call("create", &[Value::from_vec(notif_create_values)], &Object::new()).await?;
        }

        // NOTE:
        //   1. for more than 50 followers, use the queue system
        //   2. do not send emails immediately if the registry is not loaded,
        //      to prevent sending email during a simple update of the database
        //      using the command-line.
        // if force_send := self.env.context.get('mail_notify_force_send', force_send):
        if recs.env().context().get("mail_notify_force_send").map_or(force_send, Value::is_truthy) {
            let force_send_limit = ret_value(
                recs.env()
                    .model("ir.config_parameter")
                    .sudo(true)
                    .call("get_int", &[v!("mail.mail.force.send.limit")], &vals! {"default": 100})
                    .await?,
                "ir.config_parameter.get_int",
            )?
            .to_i64()
            .unwrap_or(100);
            force_send = (emails.len() as i64) < force_send_limit;
        }
        if force_send {
            // unless asked specifically, send emails after the transaction to
            // avoid side effects due to emails being sent while the
            // transaction fails
            if send_after_commit {
                emails.call("send_after_commit", &[], &Object::new()).await?;
            } else {
                emails.call("send", &[], &Object::new()).await?;
            }
        }

        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_notify_get_classified_recipients_iterator(self, message,
    /// recipients_data, *, model_description=False, force_email_company=False,
    /// force_email_lang=False, force_record_name=False, force_header=False,
    /// force_footer=False, subtitles=None)` (mail_thread.py:3790): make
    /// groups of recipients, based on 'recipients_data' which is a list of
    /// recipients information.
    ///
    /// Purpose of this method is to group them by main usage ('user',
    /// 'portal_user', 'follower', 'customer', ... see
    /// ``@_notify_get_recipients_classify``) and lang. Each group is linked to
    /// an evaluation context to render the notification layout.
    ///
    /// Python is a generator; the port returns the list of
    /// ``(lang, render_values, recipients_group)`` triples (the port
    /// snapshots the ``render_values`` dict mutated for each group — the
    /// Python consumers read it right away, see the status file).
    pub async fn _notify_get_classified_recipients_iterator(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        let model_description: Value = p.get("model_description", Value::Bool(false))?;
        let force_email_company: Value = p.get("force_email_company", Value::Bool(false))?;
        let force_email_lang: Value = p.get("force_email_lang", Value::Bool(false))?;
        let force_record_name: Value = p.get("force_record_name", Value::Bool(false))?;
        let force_header: Value = p.get("force_header", Value::Bool(false))?;
        let force_footer: Value = p.get("force_footer", Value::Bool(false))?;
        let subtitles: Option<Value> = p.opt("subtitles")?;
        let (_, _notify_kwargs) = p.remaining();
        let message = message_of_value(recs, &message_value);
        let message_model = message.get("model").await?;

        // lang_to_recipients: the recipients grouped by
        //   lang_code or force_email_lang or self.env.lang
        let env_lang = recs.env().lang().await?;
        let mut lang_to_recipients: Vec<(Option<String>, Vec<Value>)> = Vec::new();
        for data in recipients_data.as_slice().unwrap_or_default() {
            // filter active lang: lang_code = bool(res.lang._lang_get(code)) and code
            let mut lang_code: Option<String> = data
                .as_object()
                .and_then(|obj| obj.get("lang"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|code| !code.is_empty());
            if let Some(code) = &lang_code {
                let lang_exists = ret_value(
                    recs.env().model("res.lang").call("_lang_get", &[v!(code)], &Object::new()).await?,
                    "res.lang._lang_get",
                )?
                .is_truthy();
                if !lang_exists {
                    lang_code = None;
                }
            }
            let forced_lang = match &force_email_lang {
                Value::Str(code) if !code.is_empty() => Some(code.clone()),
                _ => None,
            };
            let key = lang_code.or(forced_lang).or(env_lang.clone());
            match lang_to_recipients.iter_mut().find(|(known, _)| *known == key) {
                Some((_, list)) => list.push(data.clone()),
                None => lang_to_recipients.push((key, vec![data.clone()])),
            }
        }

        let mut results: Vec<Value> = Vec::new();
        for (lang, lang_recipients_data) in lang_to_recipients {
            let record_wlang = match &lang {
                Some(code) => recs.with_context(vals! {"lang": code.clone()}),
                None => recs.with_context(vals! {"lang": null}),
            };
            // lang_model_description = model_description or
            // record_wlang._get_model_description(message.model)
            let lang_model_description = if model_description.is_truthy() {
                model_description.clone()
            } else {
                ret_value(
                    record_wlang.call("_get_model_description", &[message_model.clone()], &Object::new()).await?,
                    "_get_model_description",
                )?
            };
            let recipients_groups_list = ret_value(
                record_wlang.call(
                    "_notify_get_recipients_classify",
                    &[message_value.clone(), Value::from_vec(lang_recipients_data), lang_model_description.clone()],
                    &Object::new(),
                )
                .await?,
                "_notify_get_recipients_classify",
            )?;
            let render_values = ret_value(
                record_wlang.call(
                    "_notify_by_email_prepare_rendering_context",
                    &[message_value.clone()],
                    &vals! {
                        "model_description": lang_model_description,
                        "force_email_company": force_email_company.clone(),
                        "force_email_lang": lang.clone().map(Value::from).unwrap_or(Value::Null),
                        "force_header": force_header.clone(),
                        "force_footer": force_footer.clone(),
                        "force_record_name": force_record_name.clone(),
                    },
                )
                .await?,
                "_notify_by_email_prepare_rendering_context",
            )?;
            let mut render_values_obj = Object::from_value(&render_values)?;
            if let Some(subtitles) = &subtitles {
                if subtitles.is_truthy() {
                    render_values_obj.insert("subtitles".to_string(), subtitles.clone());
                }
            }

            for recipients_group in recipients_groups_list.as_slice().unwrap_or_default() {
                // if not render_values['show_unfollow']: render_values[
                //     'show_unfollow'] = any(r['is_follower'] for r in
                //     recipients_group['recipients_data'] if r['id'] and r['uid']
                //     and not r['ushare'])
                let show_unfollow =
                    render_values_obj.get("show_unfollow").cloned().unwrap_or(Value::Bool(false));
                if !show_unfollow.is_truthy() {
                    let mut any_follower = false;
                    if let Some(group_obj) = recipients_group.as_object() {
                        for r in group_obj.get("recipients_data").and_then(Value::as_slice).unwrap_or_default()
                        {
                            let Some(obj) = r.as_object() else { continue };
                            let id_truthy = obj.get("id").is_some_and(Value::is_truthy);
                            let uid_truthy = obj.get("uid").is_some_and(Value::is_truthy);
                            let not_ushare = !obj.get("ushare").is_some_and(Value::is_truthy);
                            let is_follower = obj.get("is_follower").is_some_and(Value::is_truthy);
                            if id_truthy && uid_truthy && not_ushare && is_follower {
                                any_follower = true;
                                break;
                            }
                        }
                    }
                    render_values_obj.insert("show_unfollow".to_string(), v!(any_follower));
                }
                // yield (lang, render_values, recipients_group) — the port
                // snapshots the mutated render_values per group
                results.push(Value::Tuple(vec![
                    lang.clone().map(Value::from).unwrap_or(Value::Null),
                    Value::Object(render_values_obj.clone()),
                    recipients_group.clone(),
                ]));
            }
        }
        Ok(Ret::Value(Value::from_vec(results)))
    }
}
