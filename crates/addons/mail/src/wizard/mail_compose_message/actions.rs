//! Port of the CRUD/actions part of
//! `odoo/addons/mail/wizard/mail_compose_message.py` lines 765-1043 (unit
//! mail-wiz-mail_compose_message): the autovacuum GC, the message
//! scheduling/update/send actions, the mass-mail sending loop and the
//! save-as-template actions.
//!
//! Same-class seams (`_prepare_mail_values`, `_manage_mail_values`,
//! `_evaluate_res_ids`, `_prepare_schedule_message_post_values`,
//! `_action_send_mail_mass_mail`, …) and the `mail_compose_message_2` unit's
//! methods go through `recs.call(...)`; recordsets travel through those calls
//! as ids (the `shared` helpers).

use odoo::prelude::*;
use odoo_orm::fields_temporal;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::mail::{email_split_and_format_normalize, is_html_empty};
use odoo_tools::misc::clean_context;

use super::shared::{
    db_id, domain_value, id_or_false, into_value, parse_res_ids, rec_ids_value, ret_object,
    ret_records, ret_value, reopen,
};

method! {
    /// `_gc_lost_attachments(self)` (mail_compose_message.py:765),
    /// `@api.autovacuum`: garbage collect lost mail attachments.
    ///
    /// Those are attachments:
    ///
    /// - linked to res_model 'mail.compose.message', the composer wizard
    /// - with res_id 0, because they were created outside of an existing
    ///   wizard (typically user input through Chatter or reports
    ///   created on-the-fly by the templates)
    /// - unused since at least one day (create_date and write_date)
    pub async fn _gc_lost_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `limit_date = fields.Datetime.subtract(fields.Datetime.now(), days=1)`
        let limit_date =
            fields_temporal::subtract(fields_temporal::datetime_now(), odoo_tools::date_utils::RelativeDelta::days(1))?;
        // Python:
        //   self.env['ir.attachment'].search([
        //       ('res_model', '=', self._name), ('res_id', '=', 0),
        //       ('create_date', '<', limit_date), ('write_date', '<', limit_date)]).unlink()
        let domain = odoo_orm::domains::Domain::condition("res_model", "=", v!("mail.compose.message"))
            .and_(odoo_orm::domains::Domain::condition("res_id", "=", v!(0)))
            .and_(odoo_orm::domains::Domain::condition("create_date", "<", Value::Datetime(limit_date)))
            .and_(odoo_orm::domains::Domain::condition("write_date", "<", Value::Datetime(limit_date)));
        recs.model("ir.attachment")
            .search(&domain_value(&domain), 0, None, None)
            .await?
            .unlink()
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_schedule_message(self)` (mail_compose_message.py:789).
    pub async fn action_schedule_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_action_schedule_message", &[], &Object::new()).await?;
        Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
    }
}

method! {
    /// `_prepare_schedule_message_post_values(self, post_values)`
    /// (mail_compose_message.py:793): override this method to add additional
    /// values to the 'mail.scheduled.message' record creation. This is useful
    /// for custom modules that need to add specific fields to the scheduled
    /// message.
    ///
    /// :param post_values: dict of post values to be used for the scheduled message
    /// :param wizard: mail.compose.message record that is used to schedule the message
    /// :return: dict of additional values to be added to the scheduled message creation
    pub async fn _prepare_schedule_message_post_values(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let post_values: Object = p.get("post_values", Object::new())?;
        p.done()?;
        recs.ensure_one()?;
        // Python pops the fixed keys of post_values, then dumps what is left
        let mut post_values = post_values.clone();
        let pop = |values: &mut Object, key: &str| -> Value {
            values.shift_remove(key).unwrap_or(Value::Bool(false))
        };
        let res_ids = into_value(recs.call("_evaluate_res_ids", &[], &Object::new()).await?);
        let first_res_id = parse_res_ids(&res_ids)?
            .first()
            .copied()
            .ok_or_else(|| OdooError::internal("_evaluate_res_ids returned no record id"))?;
        let attachment_ids = pop(&mut post_values, "attachment_ids");
        let author_id = pop(&mut post_values, "author_id");
        let body = pop(&mut post_values, "body");
        let partner_cc_ids = pop(&mut post_values, "partner_cc_ids");
        let partner_ids = pop(&mut post_values, "partner_ids");
        let scheduled_date = pop(&mut post_values, "scheduled_date");
        let subject = pop(&mut post_values, "subject");
        // Python: `'notification_parameters': json.dumps(post_values)` — last to
        // not include popped post_values
        let notification_parameters = Value::Object(post_values).to_json().to_string();
        let result = vals! {
            "attachment_ids": attachment_ids,
            "author_id": author_id,
            "body": body,
            "composition_comment_option": recs.get("composition_comment_option").await?,
            "is_note": recs.get("subtype_is_log").await?,
            "model": recs.get("model").await?,
            "partner_cc_ids": partner_cc_ids,
            "partner_ids": partner_ids,
            "res_id": first_res_id,
            "scheduled_date": scheduled_date,
            "send_context": Value::Object(clean_context(recs.env().context())),
            "subject": subject,
            "notification_parameters": notification_parameters,
        };
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_action_schedule_message(self)` (mail_compose_message.py:817): create
    /// a 'scheduled message' to be posted automatically later.
    pub async fn _action_schedule_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // currently only allowed in mono-comment mode
        for wizard in recs.iter() {
            if wizard.get("composition_mode").await?.as_str() != Some("comment")
                || wizard.get("composition_batch").await?.is_truthy()
            {
                // Python: `raise UserError(_("A message can only be scheduled in monocomment mode"))`
                return Err(OdooError::user("A message can only be scheduled in monocomment mode"));
            }
        }
        let mut create_values: Vec<Object> = Vec::new();
        // some actions might be triggered on message post based on some context keys
        let _cleaned_ctx = clean_context(recs.env().context());
        for wizard in recs.iter() {
            let res_ids = into_value(wizard.call("_evaluate_res_ids", &[], &Object::new()).await?);
            let res_id = parse_res_ids(&res_ids)?
                .first()
                .copied()
                .ok_or_else(|| OdooError::internal("_evaluate_res_ids returned no record id"))?;
            // Python:
            //   post_values = self._manage_mail_values(self._prepare_mail_values([res_id])).get(res_id)
            let mail_values_all = ret_object(
                recs.call(
                    "_manage_mail_values",
                    &[into_value(recs.call("_prepare_mail_values", &[Value::from_vec(vec![v!(res_id)])], &Object::new()).await?)],
                    &Object::new(),
                ).await?,
                "_manage_mail_values",
            )?;
            let post_values = mail_values_all
                .get(&res_id.to_string())
                .cloned()
                .unwrap_or(Value::Bool(false));
            if !post_values.is_truthy() {
                continue;
            }
            if !post_values
                .as_object()
                .and_then(|values| values.get("scheduled_date"))
                .is_some_and(Value::is_truthy)
            {
                // Python: `raise UserError(_("A scheduled date is needed to schedule a message"))`
                return Err(OdooError::user("A scheduled date is needed to schedule a message"));
            }
            let values = ret_object(
                wizard.call("_prepare_schedule_message_post_values", &[post_values], &Object::new()).await?,
                "_prepare_schedule_message_post_values",
            )?;
            create_values.push(values);
        }
        let scheduled = recs.model("mail.scheduled.message").create(create_values).await?;
        Ok(scheduled.into())
    }
}

method! {
    /// `action_update_message(self)` (mail_compose_message.py:835).
    pub async fn action_update_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let default_message_id = recs
            .env()
            .context()
            .get("default_message_id")
            .cloned()
            .ok_or_else(|| OdooError::internal("action_update_message requires 'default_message_id' in the context"))?;
        let message = recs.model("mail.message").browse(super::shared::ids_of_value(&default_message_id));
        let message_model = message.get("model").await?;
        let message_res_id = message.get("res_id").await?;
        let record = recs
            .env()
            .try_model(message_model.as_str().unwrap_or_default())?
            .browse(message_res_id.as_i64().into_iter().collect::<Vec<_>>());
        // Python:
        //   record._message_update_content(
        //       message,
        //       body=self._get_body_with_full_composer_marker() or None,
        //       attachment_ids=self.attachment_ids.ids,
        //       partner_ids=self.partner_ids.ids)
        let body_marker = into_value(recs.call("_get_body_with_full_composer_marker", &[], &Object::new()).await?);
        let body = if body_marker.is_truthy() { body_marker } else { Value::Null };
        record
            .call(
                "_message_update_content",
                &[rec_ids_value(&message)?],
                &vals! {
                    "body": body,
                    "attachment_ids": Value::from_vec(recs.recs("attachment_ids").await?.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
                    "partner_ids": Value::from_vec(recs.recs("partner_ids").await?.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
                },
            )
            .await?;
        Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
    }
}

method! {
    /// `action_send_mail(self)` (mail_compose_message.py:847): used for
    /// action button that do not accept arguments.
    pub async fn action_send_mail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_action_send_mail", &[], &vals! {"auto_commit": false}).await?;
        let res_ids = into_value(recs.call("_evaluate_res_ids", &[], &Object::new()).await?);
        let ids = parse_res_ids(&res_ids)?;
        let mut record_name = Value::Bool(false);
        let model = recs.get("model").await?;
        if model.is_truthy() && ids.len() == 1 && recs.get("composition_mode").await?.as_str() == Some("comment") {
            let record = recs.env().try_model(model.as_str().unwrap_or_default())?.browse(Id::Db(ids[0]));
            record_name = record.get("display_name").await?;
        }
        Ok(Ret::Value(Value::Object(vals! {
            "type": "ir.actions.client",
            "tag": "action_send_mail_callback",
            "params": v!({"record_name": record_name}),
        })))
    }
}

method! {
    /// `_action_send_mail(self, auto_commit=False)` (mail_compose_message.py:862):
    /// process the wizard content and proceed with sending the related
    /// email(s), rendering any template patterns on the fly if needed.
    ///
    /// :return: a tuple ``(result_mails_su, result_messages)`` where:
    ///
    /// * ``result_mails_su`` -- in mass mode, sent emails (as sudo)
    /// * ``result_messages`` -- in comment mode, posted messages
    pub async fn _action_send_mail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let auto_commit: bool = p.get("auto_commit", false)?;
        p.done()?;
        // Python: `result_mails_su, result_messages = self.env['mail.mail'].sudo(), self.env['mail.message']`
        let mut result_mails_su = recs.model("mail.mail").sudo(true);
        let mut result_messages = recs.model("mail.message");

        for wizard in recs.iter() {
            let res_ids = if wizard.get("res_domain").await?.is_truthy() {
                let search_domain = into_value(wizard.call("_evaluate_res_domain", &[], &Object::new()).await?);
                let model = wizard.get("model").await?;
                recs.env()
                    .try_model(model.as_str().unwrap_or_default())?
                    .search(&search_domain, 0, None, None)
                    .await?
                    .int_ids()?
            } else {
                let evaluated = into_value(wizard.call("_evaluate_res_ids", &[], &Object::new()).await?);
                parse_res_ids(&evaluated)?
            };
            // in comment mode: raise here as anyway message_post will raise.
            if res_ids.is_empty() && wizard.get("composition_mode").await?.as_str() == Some("comment") {
                // Python:
                //   raise ValueError(_('Mail composer in comment mode should run on at least one
                //       record. No records found (model %(model_name)s).', model_name=wizard.model))
                let model_name = wizard.get("model").await?.to_string();
                return Err(OdooError::internal(format!(
                    "Mail composer in comment mode should run on at least one record. No records found (model {model_name})."
                )));
            }

            if wizard.get("composition_mode").await?.as_str() == Some("mass_mail") {
                let sent = ret_records(
                    wizard.call(
                        "_action_send_mail_mass_mail",
                        &[Value::from_vec(res_ids.iter().map(|id| v!(*id)))],
                        &vals! {"auto_commit": auto_commit},
                    ).await?,
                    &recs.model("mail.mail"),
                    "_action_send_mail_mass_mail",
                )?;
                result_mails_su = result_mails_su.concat_one(&sent)?;
            } else {
                let posted = ret_records(
                    wizard.call("_action_send_mail_comment", &[Value::from_vec(res_ids.iter().map(|id| v!(*id)))], &Object::new()).await?,
                    &recs.model("mail.message"),
                    "_action_send_mail_comment",
                )?;
                result_messages = result_messages.concat_one(&posted)?;
            }
        }

        // Python: `return result_mails_su, result_messages` — a tuple of
        // recordsets travels as the pair of their id lists
        Ok(Ret::Value(Value::from_vec(vec![
            rec_ids_value(&result_mails_su)?,
            rec_ids_value(&result_messages)?,
        ])))
    }
}

method! {
    /// `_get_body_with_full_composer_marker(self)` (mail_compose_message.py:895).
    pub async fn _get_body_with_full_composer_marker(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let body = recs.get("body").await?;
        let body_text = body.as_str().unwrap_or_default();
        if is_html_empty(Some(body_text)) || body_text.contains("data-o-mail-full-composer") {
            return Ok(Ret::Value(body));
        }
        // Python: `Markup('<span data-o-mail-full-composer="1"></span>') + self.body`
        Ok(Ret::Value(Value::from(format!(
            "<span data-o-mail-full-composer=\"1\"></span>{body_text}"
        ))))
    }
}

method! {
    /// `_action_send_mail_comment(self, res_ids)` (mail_compose_message.py:901):
    /// send in comment mode. It calls message_post on model, or the generic
    /// implementation of it if not available (as message_notify).
    pub async fn _action_send_mail_comment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        p.done()?;
        recs.ensure_one()?;
        if recs.env().context().get("is_full_composer").is_some_and(Value::is_truthy) {
            let body = into_value(recs.call("_get_body_with_full_composer_marker", &[], &Object::new()).await?);
            recs.set("body", body).await?;
        }
        // Python: `post_values_all = self._manage_mail_values(self._prepare_mail_values(res_ids))`
        let post_values_all = ret_object(
            recs.call(
                "_manage_mail_values",
                &[into_value(recs.call("_prepare_mail_values", &[Value::from_vec(res_ids.iter().map(|id| v!(*id)))], &Object::new()).await?)],
                &Object::new(),
            ).await?,
            "_manage_mail_values",
        )?;
        // Python:
        //   ActiveModel = (self.env[self.model] if self.model
        //                  and hasattr(self.env[self.model], 'message_post')
        //                  else self.env['mail.thread']).with_context(
        //                      email_notification_allow_header=self.email_notification_allow_header)
        let model = recs.get("model").await?;
        let allow_header = recs.get("email_notification_allow_header").await?;
        let active_model = if model.is_truthy()
            && recs.env().contains_model(model.as_str().unwrap_or_default())
            && super::shared::has_method(&recs.env().try_model(model.as_str().unwrap_or_default())?, "message_post")
        {
            recs.env().try_model(model.as_str().unwrap_or_default())?
        } else {
            recs.model("mail.thread")
        }
        .with_context(vals! {"email_notification_allow_header": allow_header});
        let mut active_model = active_model;
        if recs.get("composition_batch").await?.is_truthy() {
            // add context key to avoid subscribing the author
            active_model = active_model.with_context(vals! {"mail_post_autofollow_author_skip": true});
        }
        let mut messages = recs.model("mail.message");
        for (res_id_key, post_values_value) in &post_values_all {
            let res_id = res_id_key.parse::<i64>().map_err(|_| {
                OdooError::internal("_prepare_mail_values keys must be record ids")
            })?;
            let mut post_values = post_values_value.as_object().cloned().unwrap_or_default();
            if active_model.model_name() == "mail.thread" {
                post_values.shift_remove("message_type"); // forced to user_notification
                post_values.shift_remove("parent_id"); // not supported in notify
                if model.is_truthy() {
                    post_values.insert("model".to_string(), model.clone());
                    post_values.insert("res_id".to_string(), v!(res_id));
                }
                let message = ret_records(
                    active_model.call("message_notify", &[], &post_values).await?,
                    &recs.model("mail.message"),
                    "message_notify",
                )?;
                if message.is_empty() {
                    // if message_notify returns an empty record set, no recipients where found.
                    // Python: `raise UserError(_("No recipient found."))`
                    return Err(OdooError::user("No recipient found."));
                }
                messages = messages.concat_one(&message)?;
            } else {
                let posted = ret_records(
                    active_model
                        .browse(Id::Db(res_id))
                        .call("message_post", &[], &post_values)
                        .await?,
                    &recs.model("mail.message"),
                    "message_post",
                )?;
                messages = messages.concat_one(&posted)?;
            }
        }
        Ok(messages.into())
    }
}

method! {
    /// `_action_send_mail_mass_mail(self, res_ids, auto_commit=False)`
    /// (mail_compose_message.py:931): send in mass mail mode. Mails are
    /// sudo-ed, as when going through _prepare_mail_values standard access
    /// rights on related records will be checked when browsing them to
    /// compute mail values. If people have access to the records they have
    /// rights to create lots of emails in sudo as it is considered as a
    /// technical model.
    pub async fn _action_send_mail_mass_mail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        let auto_commit: bool = p.get("auto_commit", false)?;
        p.done()?;
        // Python: `mails_sudo = self.env['mail.mail'].sudo()`
        let mut mails_sudo = recs.model("mail.mail").sudo(true);

        // Python: `batch_size = self.env['ir.config_parameter'].sudo().get_int('mail.batch_size')
        //          or self._batch_size or 50` — be sure to not have 0, as otherwise no iteration is done
        let batch_size = ret_value(
            recs.model("ir.config_parameter").sudo(true).call("get_int", &[v!("mail.batch_size")], &Object::new()).await?,
            "ir.config_parameter.get_int",
        )?
        .to_i64()
        .filter(|size| *size != 0)
        .unwrap_or_else(|| batch_size_of(recs));
        let mut counter_mails_done = 0_i64;
        for res_ids_iter in odoo_tools::misc::split_every(batch_size as usize, res_ids.clone()) {
            // Python:
            //   prepared_mail_values_filtered = self._manage_mail_values(self._prepare_mail_values(res_ids_iter))
            let prepared_mail_values_filtered = ret_object(
                recs.call(
                    "_manage_mail_values",
                    &[into_value(recs.call("_prepare_mail_values", &[Value::from_vec(res_ids_iter.iter().map(|id| v!(*id)))], &Object::new()).await?)],
                    &Object::new(),
                ).await?,
                "_manage_mail_values",
            )?;
            let mail_create_vals: Vec<Object> = prepared_mail_values_filtered
                .values()
                .filter_map(|values| values.as_object().cloned())
                .collect();
            let iter_mails_sudo = recs
                .model("mail.mail")
                .sudo(true)
                .create(mail_create_vals)
                .await?;
            let notification_values = into_value(
                recs.call("_generate_mail_notification_values", &[rec_ids_value(&iter_mails_sudo)?], &Object::new()).await?,
            );
            let notification_vals: Vec<Object> = notification_values
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(|values| values.as_object().cloned().unwrap_or_default())
                .collect();
            recs.model("mail.notification").create(notification_vals).await?;
            mails_sudo = mails_sudo.concat_one(&iter_mails_sudo)?;

            // Python:
            //   records = self.env[self.model].browse(prepared_mail_values_filtered.keys())
            //            if self.model and hasattr(self.env[self.model], 'message_post') else False
            let model = recs.get("model").await?;
            let records = if model.is_truthy()
                && recs.env().contains_model(model.as_str().unwrap_or_default())
                && super::shared::has_method(&recs.env().try_model(model.as_str().unwrap_or_default())?, "message_post")
            {
                let ids: Vec<Id> = prepared_mail_values_filtered
                    .keys()
                    .filter_map(|key| key.parse::<i64>().ok())
                    .map(Id::Db)
                    .collect();
                Some(recs.env().try_model(model.as_str().unwrap_or_default())?.browse(ids))
            } else {
                None
            };
            if let Some(records) = records.filter(|records| !records.is_empty()) {
                records.call("_message_mail_after_hook", &[rec_ids_value(&iter_mails_sudo)?], &Object::new()).await?;
            }

            if recs.get("force_send").await?.is_truthy() {
                // as 'send' does not filter out scheduled mails (only 'process_email_queue'
                // does) we need to do it manually
                // Python:
                //   iter_mails_sudo_tosend = iter_mails_sudo.filtered(
                //       lambda mail: not mail.scheduled_date or mail.scheduled_date <= datetime.datetime.utcnow())
                let now = fields_temporal::datetime_now();
                let iter_mails_sudo_tosend = iter_mails_sudo
                    .filtered(|mail| {
                        Box::pin(async move {
                            let scheduled_date = mail.get("scheduled_date").await?;
                            // mail.mail.scheduled_date is a Datetime field
                            let scheduled = scheduled_date.as_datetime();
                            Ok(scheduled.is_none() || scheduled.is_some_and(|date| date <= now))
                        })
                    })
                    .await?;
                if !iter_mails_sudo_tosend.is_empty() {
                    iter_mails_sudo_tosend.call("send", &[], &vals! {"auto_commit": auto_commit}).await?;
                    continue;
                }
            }
            // sending emails will commit and invalidate cache; in case we do not force
            // send better void the cache and commit what is already generated to avoid
            // running several times on same records in case of issue
            if auto_commit {
                counter_mails_done += prepared_mail_values_filtered.len() as i64;
                recs.model("ir.cron")
                    .call(
                        "_commit_progress",
                        &[],
                        &vals! {
                            "processed": counter_mails_done,
                            "remaining": res_ids.len() as i64 - counter_mails_done,
                        },
                    )
                    .await?;
            }
            recs.env().invalidate_all(true).await?;
        }

        Ok(mails_sudo.into())
    }
}

/// `self._batch_size` (the class attribute of the Python wizard).
fn batch_size_of(_recs: &Records) -> i64 {
    super::MailComposeMessage::BATCH_SIZE
}

method! {
    /// `_generate_mail_notification_values(self, mails)`
    /// (mail_compose_message.py:974).
    pub async fn _generate_mail_notification_values(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mails: Value = p.get("mails", Value::Null)?;
        p.done()?;
        let mails = recs.model("mail.mail").browse(super::shared::ids_of_value(&mails));
        let auto_delete = recs.get("auto_delete").await?.is_truthy();
        let auto_delete_keep_log = recs.get("auto_delete_keep_log").await?.is_truthy();
        if auto_delete && !auto_delete_keep_log {
            return Ok(Ret::Value(v!([])));
        }

        // Python: `zip(mails, mails._get_notification_values())` — the
        // notification values travel as a list of dicts, one per mail
        let notification_values = ret_value(
            mails.call("_get_notification_values", &[], &Object::new()).await?,
            "mail.mail._get_notification_values",
        )?;
        let mut create_vals_all: Vec<Value> = Vec::new();
        let mails_list = mails.iter().collect::<Vec<_>>();
        let notif_values = notification_values.as_slice().unwrap_or_default();
        for (mail, notif_base_values) in mails_list.iter().zip(notif_values) {
            let email_to = mail.get("email_to").await?;
            let email_cc = mail.get("email_cc").await?;
            // Python: `emails = set(tools.mail.email_split_and_format_normalize(f'{mail.email_to or ""}, {mail.email_cc or ""}'))`
            let joined = format!(
                "{}, {}",
                email_to.as_str().unwrap_or_default(),
                email_cc.as_str().unwrap_or_default()
            );
            let mut emails = email_split_and_format_normalize(&joined);
            // Python: `emails = emails or ([mail.email_to] if mail.email_to else "")`
            if emails.is_empty() && email_to.is_truthy() {
                emails = vec![email_to.to_string()];
            }
            // Python: `all_recipients = mail.recipient_ids | mail.recipient_cc_ids`
            let all_recipients = mail
                .recs("recipient_ids")
                .await?
                .union_one(&mail.recs("recipient_cc_ids").await?)?;
            if all_recipients.is_empty() && emails.is_empty() {
                // if no recipient, the email will have mail_email_missing failure_type
                create_vals_all.push(notif_base_values.clone());
            } else {
                for partner in all_recipients.iter() {
                    let mut values = notif_base_values.as_object().cloned().unwrap_or_default();
                    values.insert("res_partner_id".to_string(), id_or_false(&partner)?);
                    values.insert("mail_email_address".to_string(), partner.get("email").await?);
                    create_vals_all.push(Value::Object(values));
                }
                for email in &emails {
                    let mut values = notif_base_values.as_object().cloned().unwrap_or_default();
                    values.insert("mail_email_address".to_string(), Value::from(email.as_str()));
                    create_vals_all.push(Value::Object(values));
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(create_vals_all)))
    }
}

method! {
    /// `open_template_creation_wizard(self)` (mail_compose_message.py:994):
    /// hit save as template button: opens a wizard that prompts for the
    /// template's subject. `create_mail_template` is called when saving the
    /// new wizard.
    pub async fn open_template_creation_wizard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let view_ref = recs
            .env()
            .ref_("mail.mail_compose_message_view_form_template_save", true)
            .await?
            .ok_or_else(|| OdooError::internal("mail.mail_compose_message_view_form_template_save not found"))?;
        // Python: `view_id: self.env.ref('...').id`
        let view_id = id_or_false(&view_ref)?;
        Ok(Ret::Value(Value::Object(vals! {
            "type": "ir.actions.act_window",
            "view_mode": "form",
            "view_id": view_id,
            // Python: `_('Create a Mail Template')`
            "name": "Create a Mail Template",
            "res_model": "mail.compose.message",
            "context": v!({"dialog_size": "medium"}),
            "target": "new",
            "res_id": v!(db_id(&recs.id()?)?),
        })))
    }
}

method! {
    /// `create_mail_template(self)` (mail_compose_message.py:1010): creates a
    /// mail template with the current mail composer's fields.
    pub async fn create_mail_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let model = recs.get("model").await?;
        if !model.is_truthy() || !recs.env().contains_model(model.as_str().unwrap_or_default()) {
            // Python: `raise UserError(_('Template creation from composer requires a valid model.'))`
            return Err(OdooError::user("Template creation from composer requires a valid model."));
        }
        let model_id = ret_value(
            recs.model("ir.model").call("_get_id", &[model.clone()], &Object::new()).await?,
            "ir.model._get_id",
        )?;
        let mut template_body = recs.get("body").await?;
        if template_body.is_truthy() {
            // Python: `html_remove_xpath(template_body, "//*[hasclass('o_mail_reply_container')]")`
            template_body = Value::from(odoo_tools::mail::html_remove_xpath(
                template_body.as_str().unwrap_or_default(),
                "//*[hasclass('o_mail_reply_container')]",
            ));
        }
        let values = vals! {
            "name": recs.get("template_name").await?,
            "body_html": template_body,
            "model_id": model_id,
            "use_default_to": true,
            "user_id": v!(recs.env().uid()),
        };
        let template = recs.model("mail.template").create(vec![values]).await?;

        let attachment_ids = recs.recs("attachment_ids").await?;
        if !attachment_ids.is_empty() {
            // Python:
            //   attachments = self.env['ir.attachment'].sudo().browse(self.attachment_ids.ids).filtered(
            //       lambda a: a.res_model == 'mail.compose.message' and a.create_uid.id == self.env.uid)
            let uid = recs.env().uid();
            let attachments = recs
                .model("ir.attachment")
                .sudo(true)
                .browse(attachment_ids.int_ids()?)
                .filtered(|a| {
                    Box::pin(async move {
                        let res_model = a.get("res_model").await?;
                        let create_uid = a.recs("create_uid").await?;
                        Ok(res_model.as_str() == Some("mail.compose.message") && create_uid.id()?.as_i64() == Some(uid))
                    })
                })
                .await?;
            if !attachments.is_empty() {
                attachments
                    .write(vals! {"res_model": template.model_name(), "res_id": db_id(template.ids().first().expect("template id"))?})
                    .await?;
                template.set("attachment_ids", rec_ids_value(&attachment_ids)?).await?;
            }
        }

        // save the new cleaned template, keep the original body
        recs.write(vals! {"template_id": id_or_false(&template)?, "body": recs.get("body").await?}).await?;
        // Python: `_reopen(self, self.id, self.model, context={**self.env.context, 'dialog_size': 'large'})`
        let mut context = recs.env().context().clone();
        context.insert("dialog_size".to_string(), v!("large"));
        let res_id = Value::from(db_id(&recs.id()?)?);
        Ok(Ret::Value(Value::Object(reopen(recs, res_id, model.as_str().unwrap_or_default(), Some(context)))))
    }
}

method! {
    /// `cancel_save_template(self)` (mail_compose_message.py:1039): restore
    /// old subject when canceling the 'save as template' action as it was
    /// erased to let user give a more custom input.
    pub async fn cancel_save_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let model = recs.get("model").await?;
        let mut context = recs.env().context().clone();
        context.insert("dialog_size".to_string(), v!("large"));
        let res_id = Value::from(db_id(&recs.id()?)?);
        Ok(Ret::Value(Value::Object(reopen(recs, res_id, model.as_str().unwrap_or_default(), Some(context)))))
    }
}
