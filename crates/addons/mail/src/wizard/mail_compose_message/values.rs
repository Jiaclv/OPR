//! Port of the RENDERING / VALUES GENERATION part of
//! `odoo/addons/mail/wizard/mail_compose_message.py` lines 1049-1477 (unit
//! mail-wiz-mail_compose_message): `_invalid_email_state`,
//! `_prepare_mail_values`, `_manage_mail_values`,
//! `_prepare_mail_values_static`, `_prepare_mail_values_dynamic` and
//! `_prepare_mail_values_rendered` — the values used to create the
//! mail.mail / mail.message records (or to feed message_post).
//!
//! `mail_values_all` is the `{res_id: values}` dict of the Python source; it
//! travels as an `Object` keyed by the decimal string of the res_ids (a JSON
//! object cannot carry int keys). The unit-2 seams (`_process_mail_values_state`)
//! and the render primitives inherited from `mail.render.mixin` /
//! `mail.composer.mixin` (`_render_lang`, `_render_field`) go through
//! `recs.call(...)`.

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::shared::{db_id, extends_mail_thread, has_method, id_or_false, rec_ids_value, res_id_key, ret_object, ret_value};

method! {
    /// `_invalid_email_state(self)` (mail_compose_message.py:1049): gives
    /// state of an email when the address is invalid or missing.
    ///
    /// We consider that if not keeping logs, users will not care to correct
    /// record-wise errors as it was "send and forget". Whereas if they do keep
    /// logs, they will want to know that the message was not actually sent.
    pub async fn _invalid_email_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let auto_delete = recs.get("auto_delete").await?.is_truthy();
        let auto_delete_keep_log = recs.get("auto_delete_keep_log").await?.is_truthy();
        let state = if auto_delete && !auto_delete_keep_log { "cancel" } else { "exception" };
        Ok(Ret::Value(v!(state)))
    }
}

method! {
    /// `_prepare_mail_values(self, res_ids)` (mail_compose_message.py:1057):
    /// generate the values that will be used by send_mail to create either
    /// mail_messages or mail_mails depending on composition mode.
    ///
    /// Summarized information on generation: mail versus message fields
    /// (or both), and static (never rendered) versus dynamic (raw or rendered)
    /// versus post processed values (once other values are computed).
    ///
    /// MAIL
    ///     STA - 'auto_delete',
    ///     DYN - 'body_html',
    ///     DYN - 'email_cc',                # from template
    ///     DYN - 'email_to',                # from template
    ///     POST- 'failure_type',            # error detection
    ///     STA - 'force_send',              # notify parameter (msg) / wizard parameter (mail)
    ///     DYN - 'headers',                 # record-based (for msg: see notification process)
    ///     STA - 'is_notification',
    ///     POST- 'mailing_id',              # - mass_mailing
    ///     POST- 'mailing_trace_ids',       # - mass_mailing
    ///     STA - 'model',
    ///     DYN - 'recipient_ids',           # (from partner_ids)
    ///     DYN - 'recipient_cc_ids',        # (from partner_cc_ids)
    ///     DYN - 'res_id',
    ///     POST- 'state',                   # error detection
    ///
    /// MESSAGE
    ///     DYN - 'attachments',              # from 'report_template_ids', propagated for message_post processing
    ///     DYN - 'body',
    ///     STA - 'email_add_signature',
    ///     STA - 'email_layout_xmlid',
    ///     DYN - 'force_email_lang',        # notify parameter
    ///     STA - 'force_footer',            # notify parameter
    ///     STA - 'force_header',            # notify parameter
    ///     STA - 'mail_auto_delete',        # notify parameter
    ///     STA - 'model_description',       # notify parameter
    ///     STA - 'notify_author',           # notify parameter
    ///     STA - 'notify_author_mention',   # notify parameter
    ///     STA - 'notify_skip_followers',   # notify parameter
    ///     DYN - 'record_alias_domain_id',
    ///     DYN - 'record_company_id',
    ///
    /// BOTH
    ///     DYN - 'attachment_ids',          # also check 'attachments' for message
    ///     STA - 'author_id',
    ///     DYN - 'email_from',
    ///     STA - 'mail_activity_type_id',
    ///     STA - 'mail_server_id',
    ///     STA - 'message_type',
    ///     STA - 'parent_id',
    ///     DYN - 'partner_ids',
    ///     DYN - 'reply_to',
    ///     STA - 'reply_to_force_new',
    ///     DYN - 'scheduled_date',
    ///     DYN - 'subject',
    ///     STA - 'subtype_id',
    ///     STA - 'source_mailing_id',       # - mail_tracking_mass_mailing
    ///     STA - 'source_template_id',      # - mail_tracking
    ///     STA - 'source_view_id',          # - mail_tracking
    ///
    /// :param list res_ids: list of record IDs on which composer runs;
    ///
    /// :return: for each res_id, values to create the mail.mail or to
    ///   give to message_post, depending on composition mode;
    pub async fn _prepare_mail_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        p.done()?;
        recs.ensure_one()?;
        let email_mode = recs.get("composition_mode").await?.as_str() == Some("mass_mail");
        // Python: `rendering_mode = email_mode or self.composition_batch`
        let rendering_mode = email_mode || recs.get("composition_batch").await?.is_truthy();

        // values that do not depend on rendering mode
        let base_values = ret_object(
            recs.call("_prepare_mail_values_static", &[], &Object::new()).await?,
            "_prepare_mail_values_static",
        )?;

        let mut additional_values_all: Object = Object::new();
        // rendered based on raw content (wizard or template)
        if rendering_mode && recs.get("model").await?.is_truthy() {
            additional_values_all = ret_object(
                recs.call("_prepare_mail_values_dynamic", &[Value::from_vec(res_ids.iter().map(|id| v!(*id)))], &Object::new()).await?,
                "_prepare_mail_values_dynamic",
            )?;
        // wizard content already rendered
        } else if !rendering_mode {
            additional_values_all = ret_object(
                recs.call("_prepare_mail_values_rendered", &[Value::from_vec(res_ids.iter().map(|id| v!(*id)))], &Object::new()).await?,
                "_prepare_mail_values_rendered",
            )?;
        }

        // Python: `mail_values_all = {res_id: dict(base_values, **additional_values_all.get(res_id, {})) ...}`
        let mut mail_values_all: Object = Object::new();
        for res_id in &res_ids {
            let mut values = base_values.clone();
            if let Some(additional) = additional_values_all.get(&res_id_key(*res_id)) {
                if let Some(additional) = additional.as_object() {
                    for (key, value) in additional {
                        values.insert(key.clone(), value.clone());
                    }
                }
            }
            mail_values_all.insert(res_id_key(*res_id), Value::Object(values));
        }

        if email_mode {
            // Python: `mail_values_all = self._process_mail_values_state(mail_values_all)`
            mail_values_all = ret_object(
                recs.call("_process_mail_values_state", &[Value::Object(mail_values_all)], &Object::new()).await?,
                "_process_mail_values_state",
            )?;
            // based on previous values, compute message ID / references
            for (_res_id, mail_values) in mail_values_all.iter_mut() {
                let values = mail_values.as_object_mut().expect("mail values are dicts");
                // generate message_id directly; instead of letting mail_message create
                // method doing it. Then use it to craft references, allowing to keep
                // a trace of message_id even when email providers override it.
                // Note that if 'auto_delete' is set and if 'auto_delete_keep_log' is False,
                // mail.message is removed and parent finding based on messageID
                // may be broken, tough life
                let message_id = ret_value(
                    recs.model("mail.message").call("_get_message_id", &[Value::Object(values.clone())], &Object::new()).await?,
                    "mail.message._get_message_id",
                )?;
                values.insert("message_id".to_string(), message_id.clone());
                values.insert("references".to_string(), message_id);
            }
        }
        Ok(Ret::Value(Value::Object(mail_values_all)))
    }
}

method! {
    /// `_manage_mail_values(self, mail_values_all)` (mail_compose_message.py:1160):
    /// meant to be overridden to filter out and handle mail that must not be
    /// sent.
    ///
    /// :param dict mail_values_all: mail values by res_id
    /// :return: filtered mail_vals_all
    pub async fn _manage_mail_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_values_all: Value = p.get("mail_values_all", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(mail_values_all))
    }
}

method! {
    /// `_prepare_mail_values_static(self)` (mail_compose_message.py:1169):
    /// prepare values always valid, not rendered or dynamic whatever the
    /// composition mode and related records.
    ///
    /// :returns: a dict of (field name, value) to be used to populate
    ///   values for each res_id in '_prepare_mail_values';
    pub async fn _prepare_mail_values_static(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let email_mode = recs.get("composition_mode").await?.as_str() == Some("mass_mail");

        let subtype_id = if email_mode {
            Value::Bool(false)
        } else {
            let subtype_id = recs.get("subtype_id").await?;
            if subtype_id.is_truthy() {
                subtype_id
            } else {
                ret_value(
                    recs.model("ir.model.data").call("_xmlid_to_res_id", &[v!("mail.mt_comment")], &Object::new()).await?,
                    "ir.model.data._xmlid_to_res_id",
                )?
            }
        };

        let mut values = vals! {
            "author_id": id_or_false(&recs.recs("author_id").await?)?,
            "mail_activity_type_id": id_or_false(&recs.recs("mail_activity_type_id").await?)?,
            "mail_server_id": id_or_false(&recs.recs("mail_server_id").await?)?,
            // Python: `'message_type': 'email_outgoing' if email_mode else self.message_type`
            "message_type": if email_mode {
                Value::from("email_outgoing")
            } else {
                recs.get("message_type").await?
            },
            "parent_id": id_or_false(&recs.recs("parent_id").await?)?,
            // if manually voided, fallback on thread-based reply-to computation
            "reply_to_force_new": Value::from(
                recs.get("reply_to_force_new").await?.is_truthy() && recs.get("reply_to").await?.is_truthy()
            ),
            "subtype_id": subtype_id,
        };
        // specific to mass mailing mode
        if email_mode {
            let auto_delete = recs.get("auto_delete").await?;
            let auto_delete_truthy = auto_delete.is_truthy();
            let auto_delete_keep_log = recs.get("auto_delete_keep_log").await?.is_truthy();
            values.insert("auto_delete".to_string(), auto_delete);
            // Python: `is_notification=not self.auto_delete or self.auto_delete_keep_log`
            values.insert(
                "is_notification".to_string(),
                Value::from(!auto_delete_truthy || auto_delete_keep_log),
            );
            values.insert("model".to_string(), recs.get("model").await?);
        // specific to post mode
        } else {
            // Several custom layouts make use of the model description at rendering, e.g. in the
            // 'View <document>' button. Some models are used for different business concepts, such as
            // 'purchase.order' which is used for a RFQ and and PO. To avoid confusion, we must use a
            // different wording depending on the state of the object.
            // Therefore, we can set the description in the context from the beginning to avoid falling
            // back on the regular display_name retrieved in ``_notify_by_email_prepare_rendering_context()``.
            let model_description = recs.env().context().get("model_description").cloned().unwrap_or(Value::Null);
            let template = recs.recs("template_id").await?;
            values.insert("email_add_signature".to_string(), recs.get("email_add_signature").await?);
            values.insert("email_layout_xmlid".to_string(), recs.get("email_layout_xmlid").await?);
            values.insert("force_footer".to_string(), template.get("email_layout_force_footer").await?);
            values.insert("force_header".to_string(), template.get("email_layout_force_header").await?);
            values.insert("force_send".to_string(), recs.get("force_send").await?);
            values.insert("mail_auto_delete".to_string(), recs.get("auto_delete").await?);
            values.insert("model_description".to_string(), model_description);
            values.insert("record_alias_domain_id".to_string(), id_or_false(&recs.recs("record_alias_domain_id").await?)?);
            values.insert("record_company_id".to_string(), id_or_false(&recs.recs("record_company_id").await?)?);
            // Python: `if self.notify_author:` — force only Truthy values, keeping context fallback
            if recs.get("notify_author").await?.is_truthy() {
                values.insert("notify_author".to_string(), recs.get("notify_author").await?);
            }
            // Python: `if self.notify_author_mention:` — force only Truthy values, keeping context fallback
            if recs.get("notify_author_mention").await?.is_truthy() {
                values.insert("notify_author_mention".to_string(), recs.get("notify_author_mention").await?);
            }
            // Python: `if self.notify_skip_followers:` — force only Truthy values, no need to bloat with default Falsy
            if recs.get("notify_skip_followers").await?.is_truthy() {
                values.insert("notify_skip_followers".to_string(), recs.get("notify_skip_followers").await?);
            }
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

method! {
    /// `_prepare_mail_values_dynamic(self, res_ids)` (mail_compose_message.py:1231):
    /// generate values based on composer content as well as its template
    /// based on records given by res_ids.
    ///
    /// Part of the advanced rendering is delegated to template, notably
    /// recipients or attachments dynamic generation. See sub methods for
    /// more details.
    ///
    /// :param list res_ids: list of record IDs on which composer runs;
    ///
    /// :returns: for each res_id, the generated values used to
    ///   populate in '_prepare_mail_values';
    pub async fn _prepare_mail_values_dynamic(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        p.done()?;
        recs.ensure_one()?;
        let email_mode = recs.get("composition_mode").await?.as_str() == Some("mass_mail");

        // Python: `RecordsModel = self.env[self.model].with_prefetch(res_ids)` — the
        // port keeps no prefetch sequence (`with_prefetch` is a no-op)
        let model = recs.get("model").await?;
        let records_model = recs.env().try_model(model.as_str().unwrap_or_default())?;
        let records = records_model.browse(res_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());

        // records values
        let company = recs.env().company().await?;
        // Python: `companies = RecordsModel.browse(res_ids)._mail_get_companies(default=self.env.company)`
        // — the record-to-company dict travels as `{res_id: company_id}`
        let companies = ret_object(
            records.call("_mail_get_companies", &[], &vals! {"default": rec_ids_value(&company)?}).await?,
            "_mail_get_companies",
        )?;
        let alias_domains = ret_object(
            records.call("_mail_get_alias_domains", &[], &vals! {"default_company": rec_ids_value(&company)?}).await?,
            "_mail_get_alias_domains",
        )?;

        // langs, used currently only to propagate in comment mode for notification
        // layout translation
        let langs = ret_object(
            recs.call("_render_lang", &[Value::from_vec(res_ids.iter().map(|id| v!(*id)))], &Object::new()).await?,
            "_render_lang",
        )?;
        let subjects = ret_object(
            recs.call(
                "_render_field",
                &[v!("subject"), Value::from_vec(res_ids.iter().map(|id| v!(*id)))],
                &vals! {"compute_lang": true},
            ).await?,
            "_render_field",
        )?;
        let bodies = ret_object(
            recs.call(
                "_render_field",
                &[v!("body"), Value::from_vec(res_ids.iter().map(|id| v!(*id)))],
                &vals! {
                    "compute_lang": true,
                    // We want to preserve comments in emails so as to keep mso conditionals
                    "options": v!({"preserve_comments": email_mode}),
                },
            ).await?,
            "_render_field",
        )?;
        let emails_from = ret_object(
            recs.call("_render_field", &[v!("email_from"), Value::from_vec(res_ids.iter().map(|id| v!(*id)))], &Object::new()).await?,
            "_render_field",
        )?;

        let mut mail_values_all: Object = Object::new();
        for res_id in &res_ids {
            let key = res_id_key(*res_id);
            let mut values = vals! {
                // should be void
                "body": bodies.get(&key).cloned().unwrap_or(Value::Bool(false)),
                "email_from": emails_from.get(&key).cloned().unwrap_or(Value::Bool(false)),
                "scheduled_date": Value::Bool(false),
                "subject": subjects.get(&key).cloned().unwrap_or(Value::Bool(false)),
                // record-specific environment values (company, alias_domain)
                "record_alias_domain_id": alias_domains.get(&key).cloned().unwrap_or(Value::Bool(false)),
                "record_company_id": companies.get(&key).cloned().unwrap_or(Value::Bool(false)),
            };
            // some fields are specific to mail
            if email_mode {
                values.insert("body_html".to_string(), bodies.get(&key).cloned().unwrap_or(Value::Bool(false)));
                values.insert("res_id".to_string(), v!(*res_id));
            // some fields are specific to message
            } else {
                // notify parameter to force layout lang
                values.insert("force_email_lang".to_string(), langs.get(&key).cloned().unwrap_or(Value::Bool(false)));
            }
            mail_values_all.insert(key, Value::Object(values));
        }

        // generate template-based values
        let template = recs.recs("template_id").await?;
        if !template.is_empty() {
            let allow_suggested = recs.get("composition_mode").await?.as_str() == Some("comment")
                && !recs.get("composition_batch").await?.is_truthy()
                && recs.get("message_type").await?.as_str() == Some("comment")
                && !recs.get("subtype_is_log").await?.is_truthy();
            // Python: `find_or_create_partners=self.env.context.get("mail_composer_force_partners", True)`
            let find_or_create_partners = recs
                .env()
                .context()
                .get("mail_composer_force_partners")
                .map(|value| value.is_truthy())
                .unwrap_or(true);
            let template_values = ret_object(
                recs.call(
                    "_generate_template_for_composer",
                    &[Value::from_vec(res_ids.iter().map(|id| v!(*id)))],
                    &vals! {
                        "render_fields": Value::from_vec(vec![
                            v!("attachment_ids"),
                            v!("email_to"),
                            v!("email_cc"),
                            v!("partner_ids"),
                            v!("partner_cc_ids"),
                            v!("report_template_ids"), // returned as 'attachments'
                            v!("scheduled_date"),
                        ]),
                        "allow_suggested": allow_suggested,
                        "find_or_create_partners": find_or_create_partners,
                    },
                ).await?,
                "_generate_template_for_composer",
            )?;
            for res_id in &res_ids {
                // remove attachments from template values as they should not be rendered
                let values = mail_values_all
                    .get_mut(&res_id_key(*res_id))
                    .map(|value| value.as_object_mut().expect("mail values are dicts"))
                    .ok_or_else(|| OdooError::internal("template generation returned an unknown res_id"))?;
                if let Some(template_values) = template_values
                    .get(&res_id_key(*res_id))
                    .and_then(|value| value.as_object().cloned())
                {
                    let mut template_values = template_values;
                    template_values.shift_remove("attachment_ids");
                    for (key, value) in template_values {
                        values.insert(key, value);
                    }
                }
            }
        }

        // Handle recipients. Without template, if no partner_ids is given, update
        // recipients using default recipients to be sure to notify someone
        if template.is_empty() && recs.recs("partner_ids").await?.is_empty() && email_mode {
            // Python: `default_recipients = RecordsModel.browse(res_ids)._message_get_default_recipients()`
            let default_recipients = ret_object(
                records.call("_message_get_default_recipients", &[], &Object::new()).await?,
                "_message_get_default_recipients",
            )?;
            for res_id in &res_ids {
                if let Some(defaults) = default_recipients.get(&res_id_key(*res_id)) {
                    let values = mail_values_all
                        .get_mut(&res_id_key(*res_id))
                        .map(|value| value.as_object_mut().expect("mail values are dicts"))
                        .expect("mail values are dicts");
                    if let Some(defaults) = defaults.as_object() {
                        for (key, value) in defaults {
                            values.insert(key.clone(), value.clone());
                        }
                    }
                }
            }
        }
        // TDE FIXME: seems to be missing an "else" here to add partner_ids in rendering mode

        // Handle reply-to. In update mode (force_new False), reply-to value is
        // computed from the records (to have their alias). In new mode, reply-to
        // is coming from reply_to field to render.
        let reply_to_force_new = recs.get("reply_to_force_new").await?.is_truthy();
        let reply_to_values = if !reply_to_force_new {
            // compute alias-based reply-to in batch
            // Python:
            //   reply_to_values = RecordsModel.browse(res_ids)._notify_get_reply_to_batch(
            //       defaults=emails_from, author_ids={res_id: self.author_id.id for res_id in res_ids})
            let mut author_ids = Object::new();
            let author_id = id_or_false(&recs.recs("author_id").await?)?;
            for res_id in &res_ids {
                author_ids.insert(res_id_key(*res_id), author_id.clone());
            }
            ret_object(
                records
                    .call(
                        "_notify_get_reply_to_batch",
                        &[],
                        &vals! {
                            "defaults": Value::Object(emails_from.clone()),
                            "author_ids": Value::Object(author_ids),
                        },
                    )
                    .await?,
                "_notify_get_reply_to_batch",
            )?
        } else {
            ret_object(
                recs.call("_render_field", &[v!("reply_to"), Value::from_vec(res_ids.iter().map(|id| v!(*id)))], &Object::new()).await?,
                "_render_field",
            )?
        };

        // Handle per-record update
        for res_id in &res_ids {
            let key = res_id_key(*res_id);
            let record = records_model.browse(Id::Db(*res_id));
            let values = mail_values_all
                .get_mut(&key)
                .map(|value| value.as_object_mut().expect("mail values are dicts"))
                .ok_or_else(|| OdooError::internal("mail values are missing a res_id"))?;

            // attachments. Copy attachment_ids (each has its own copies), and decode
            // attachments as required by _process_attachments_for_post
            // Python: `attachment_ids = self.attachment_ids.copy({...}).ids`
            let copied_attachments = recs.recs("attachment_ids").await?.copy(Some(vals! {
                "res_model": recs.model_name(),
                "res_id": db_id(&recs.id()?)?,
            })).await?;
            let mut attachment_ids = copied_attachments.int_ids()?;
            attachment_ids.reverse();
            let decoded_attachments = values.shift_remove("attachments").unwrap_or(v!([]));
            // email_mode: prepare processed attachments as commands for mail.mail
            if email_mode {
                // Python:
                //   process_record = record if hasattr(record, "_process_attachments_for_post")
                //                    else record.env["mail.thread"]
                let process_record = if has_method(&record, "_process_attachments_for_post") {
                    record.clone()
                } else {
                    record.model("mail.thread")
                };
                // Python:
                //   {'model': 'mail.message', 'res_id': 0} if (
                //       not hasattr(record, "_process_attachments_for_post")
                //       or (self.auto_delete and not self.auto_delete_keep_log)
                //   ) else {}  # link to record if kept in chatter, for ease of access
                let auto_delete = recs.get("auto_delete").await?.is_truthy();
                let auto_delete_keep_log = recs.get("auto_delete_keep_log").await?.is_truthy();
                let extra_values = if !has_method(&record, "_process_attachments_for_post")
                    || (auto_delete && !auto_delete_keep_log)
                {
                    vals! {"model": "mail.message", "res_id": 0}
                } else {
                    Object::new()
                };
                let processed = ret_object(
                    process_record
                        .call(
                            "_process_attachments_for_post",
                            &[decoded_attachments.clone(), Value::from_vec(attachment_ids.iter().map(|id| v!(*id)))],
                            &extra_values,
                        )
                        .await?,
                    "_process_attachments_for_post",
                )?;
                values.insert(
                    "attachment_ids".to_string(),
                    processed.get("attachment_ids").cloned().unwrap_or(v!([])),
                );
            // comment mode: prepare attachments as a list of IDs, to be processed by MailThread
            } else {
                values.insert("attachments".to_string(), decoded_attachments.clone());
                values.insert(
                    "attachment_ids".to_string(),
                    Value::from_vec(attachment_ids.iter().map(|id| v!(*id))),
                );
            }

            // headers
            if email_mode {
                // Python: `mail_values['headers'] = repr(record._notify_by_email_get_headers())`
                let headers = ret_object(
                    record.call("_notify_by_email_get_headers", &[], &Object::new()).await?,
                    "_notify_by_email_get_headers",
                )?;
                values.insert("headers".to_string(), Value::from(Value::Object(headers).py_repr()));
            }

            // recipients: transform partner_ids and partner_cc_ids (fields used in mail_message)
            // into recipient_ids and recipient_cc_ids used by mail_mail
            if email_mode {
                let mut partner_ids: Vec<i64> = values
                    .shift_remove("partner_ids")
                    .unwrap_or(v!([]))
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_i64)
                    .collect();
                let wizard_partner_ids = recs.recs("partner_ids").await?.int_ids()?;
                for pid in wizard_partner_ids {
                    if !partner_ids.contains(&pid) {
                        partner_ids.push(pid);
                    }
                }
                let mut partner_cc_ids: Vec<i64> = values
                    .shift_remove("partner_cc_ids")
                    .unwrap_or(v!([]))
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_i64)
                    .collect();
                let wizard_partner_cc_ids = recs.recs("partner_cc_ids").await?.int_ids()?;
                for pid in wizard_partner_cc_ids {
                    if !partner_cc_ids.contains(&pid) {
                        partner_cc_ids.push(pid);
                    }
                }
                // Python: `[(4, pid) for pid in partner_ids]` — the link commands
                let link_commands = |pids: &[i64]| -> Vec<Value> {
                    pids.iter().map(|pid| v!([4, *pid, 0])).collect()
                };
                values.insert("recipient_ids".to_string(), Value::from_vec(link_commands(&partner_ids)));
                values.insert("recipient_cc_ids".to_string(), Value::from_vec(link_commands(&partner_cc_ids)));
            }

            // when having no specific reply_to -> fetch rendered email_from in mailing mode
            // and don't add anything in comment mode
            let mut reply_to = reply_to_values.get(&key).cloned().unwrap_or(Value::Bool(false));
            if !reply_to.is_truthy() && email_mode {
                reply_to = values.get("email_from").cloned().unwrap_or(Value::Bool(false));
            }
            if reply_to.is_truthy() {
                values.insert("reply_to".to_string(), reply_to);
            }

            // body: render layout in email mode (comment mode is managed by the
            // notification process, see @_notify_thread_by_email)
            let recipient_ids = values.get("recipient_ids").cloned().unwrap_or(v!([]));
            let recipient_cc_ids = values.get("recipient_cc_ids").cloned().unwrap_or(Value::Bool(false));
            let email_layout_xmlid = recs.get("email_layout_xmlid").await?;
            if email_mode
                && email_layout_xmlid.is_truthy()
                && (recipient_ids.is_truthy() || recipient_cc_ids.is_truthy())
            {
                let lang = langs.get(&key).cloned().unwrap_or(Value::Bool(false));
                // Python: `all_recipient_ids = [command[1] for command in
                //          mail_values['recipient_ids'] + (mail_values.get('recipient_cc_ids') or [])]`
                let mut all_recipient_ids: Vec<i64> = recipient_ids
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .chain(recipient_cc_ids.as_slice().unwrap_or_default().iter())
                    .filter_map(|command| command.as_slice().unwrap_or_default().get(1).and_then(Value::as_i64))
                    .collect();
                let mut new_mail_message_values = vals! {
                    "body": values.get("body").cloned().unwrap_or(Value::Bool(false)),
                    "email_layout_xmlid": email_layout_xmlid.clone(),
                    "model": model.clone(),
                    "res_id": v!(*res_id),
                };
                if !template.is_empty() {
                    new_mail_message_values.insert("email_add_signature".to_string(), Value::Bool(false));
                }
                let message_inmem = recs.model("mail.message").new_record(new_mail_message_values, None, None).await?;
                // Python:
                //   layout_record = record if isinstance(record, self.pool['mail.thread']) else self.env['mail.thread']
                let layout_record = if extends_mail_thread(&record) { record.clone() } else { recs.model("mail.thread") };
                // Python:
                //   for _lang, render_values, recipients_group_data in
                //       layout_record._notify_get_classified_recipients_iterator(message_inmem,
                //           [{...} for pid in all_recipient_ids], model_description=False,
                //           force_email_lang=lang):
                let recipients_data = Value::from_vec(
                    all_recipient_ids
                        .drain(..)
                        .map(|pid| {
                            vals! {
                                "active": true,
                                "email_normalized": false, // not used in this flow anyway
                                "id": pid,
                                "is_follower": false,
                                "lang": lang.clone(),
                                "name": false, // not used in this flow anyway
                                "groups": v!([]),
                                "notif": "email",
                                "share": true,
                                "type": "customer",
                                "uid": false,
                                "ushare": false,
                            }
                        })
                        .collect::<Vec<_>>(),
                );
                let groups = ret_value(
                    layout_record
                        .call(
                            "_notify_get_classified_recipients_iterator",
                            &[rec_ids_value(&message_inmem)?, recipients_data],
                            &vals! {
                                "model_description": false, // force dynamic computation
                                "force_email_lang": lang,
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
                    let recipients_group_data = items.get(2).cloned().unwrap_or(Value::Object(Object::new()));
                    // Python: `render_values={**render_values, 'email_notification_allow_header': ...}`
                    let mut merged_render_values = render_values.as_object().cloned().unwrap_or_default();
                    merged_render_values.insert(
                        "email_notification_allow_header".to_string(),
                        recs.get("email_notification_allow_header").await?,
                    );
                    let mail_body = ret_value(
                        layout_record
                            .call(
                                "_notify_by_email_render_layout",
                                &[rec_ids_value(&message_inmem)?, recipients_group_data],
                                &vals! {"render_values": Value::Object(merged_render_values)},
                            )
                            .await?,
                        "_notify_by_email_render_layout",
                    )?;
                    values.insert("body_html".to_string(), mail_body);
                }
            }
        }

        Ok(Ret::Value(Value::Object(mail_values_all)))
    }
}

method! {
    /// `_prepare_mail_values_rendered(self, res_ids)` (mail_compose_message.py:1427):
    /// generate values that are already rendered. This is used mainly in
    /// monorecord mode, when the wizard contains value already generated
    /// (e.g. "Send by email" on a sale order, in form view).
    ///
    /// :param list res_ids: list of record IDs on which composer runs;
    ///
    /// :returns: for each res_id, the generated values used to
    ///   populate in '_prepare_mail_values';
    pub async fn _prepare_mail_values_rendered(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        p.done()?;
        recs.ensure_one()?;
        let email_mode = recs.get("composition_mode").await?.as_str() == Some("mass_mail");

        // Duplicate attachments linked to the email.template. Indeed, composer
        // duplicates attachments in mass mode. But in 'rendered' mode attachments
        // may come from an email template (same IDs). They also have to be
        // duplicated to avoid changing their ownership.
        let template = recs.recs("template_id").await?;
        let attachment_ids = recs.recs("attachment_ids").await?;
        if recs.get("composition_mode").await?.as_str() == Some("comment")
            && !template.is_empty()
            && !attachment_ids.is_empty()
        {
            let template_attachments = template.recs("attachment_ids").await?;
            let mut new_attachment_ids: Vec<i64> = Vec::new();
            for attachment in attachment_ids.iter() {
                if template_attachments.contains(&attachment)? {
                    // Python: `attachment.copy({'res_model': 'mail.compose.message', 'res_id': self.id}).id`
                    let copied = attachment
                        .copy(Some(vals! {
                            "res_model": "mail.compose.message",
                            "res_id": db_id(&recs.id()?)?,
                        }))
                        .await?;
                    new_attachment_ids.push(db_id(&copied.id()?)?);
                } else {
                    new_attachment_ids.push(db_id(attachment.ids().first().expect("attachment id"))?);
                }
            }
            new_attachment_ids.reverse();
            // Python: `self.write({'attachment_ids': [Command.set(new_attachment_ids)]})`
            let ids_value = Value::from_vec(new_attachment_ids.iter().map(|id| v!(*id)));
            let set_command = Value::from_vec(vec![v!(6), v!(0), ids_value]);
            recs.write(vals! {
                "attachment_ids": Value::from_vec(vec![set_command]),
            })
            .await?;
        }

        let attachment_ids = recs.recs("attachment_ids").await?;
        let mut values = vals! {
            "attachment_ids": Value::from_vec(attachment_ids.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
            // Python: `'body': self.body or ''`
            "body": {
                let body = recs.get("body").await?;
                if body.is_truthy() { body } else { v!("") }
            },
            "email_from": recs.get("email_from").await?,
            "partner_ids": Value::from_vec(recs.recs("partner_ids").await?.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
            "partner_cc_ids": Value::from_vec(recs.recs("partner_cc_ids").await?.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
            "scheduled_date": recs.get("scheduled_date").await?,
            // Python: `'subject': self.subject or ''`
            "subject": {
                let subject = recs.get("subject").await?;
                if subject.is_truthy() { subject } else { v!("") }
            },
        };
        if !email_mode {
            // notify parameter to force layout lang
            values.insert("force_email_lang".to_string(), recs.get("lang").await?);
        }
        // do not send void reply_to, force only given value
        // Python: `**({'reply_to': self.reply_to} if self.reply_to else {})`
        let reply_to = recs.get("reply_to").await?;
        if reply_to.is_truthy() {
            values.insert("reply_to".to_string(), reply_to);
        }

        let mail_values_all: Object = res_ids
            .iter()
            .map(|res_id| (res_id_key(*res_id), Value::Object(values.clone())))
            .collect();
        Ok(Ret::Value(Value::Object(mail_values_all)))
    }
}
