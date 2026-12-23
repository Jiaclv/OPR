//! Port of the `send_mail` entry points and the email-values sanitation of
//! `MailTemplate` (`odoo/addons/mail/models/mail_template.py`, unit
//! mail-mdl-mail_template).

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldType;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{db_id, has_method, id_or_false, into_value, rec_ids_value, ret_object, ret_records, ret_value};

method! {
    /// `_send_check_access(self, res_ids)` (mail_template.py:701).
    pub(crate) async fn _send_check_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        p.done()?;
        send_check_access_impl(recs, &res_ids).await?;
        Ok(Ret::None)
    }
}

/// The body of `_send_check_access` (mail_template.py:701).
async fn send_check_access_impl(recs: &Records, res_ids: &[i64]) -> OdooResult<()> {
    let model = recs.get("model").await?;
    // Python: `records = self.env[self.model].browse(res_ids)`
    let records = recs.env().model(model.as_str().unwrap_or_default()).browse(
        res_ids.iter().filter(|res_id| **res_id != 0).map(|res_id| Id::Db(*res_id)).collect::<Vec<_>>(),
    );
    // Python: `records.check_access('read')`
    records.check_access("read").await
}

method! {
    /// `send_mail(self, res_id, force_send=False, raise_exception=False,
    /// email_values=None, email_layout_xmlid=False)` (mail_template.py:705):
    /// Generates a new mail.mail. Template is rendered on record given by
    /// res_id and model coming from template.
    ///
    /// :param int res_id: id of the record to render the template (may be ``False`` if no record)
    /// :param bool force_send: send email immediately; otherwise use the mail
    ///     queue (recommended);
    /// :param dict email_values: update generated mail with those values to further
    ///     customize the mail;
    /// :param str email_layout_xmlid: optional notification layout to encapsulate the
    ///     generated email;
    /// :returns: id of the mail.mail that was created
    pub(crate) async fn send_mail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_id: i64 = p.get("res_id", 0)?;
        let force_send: bool = p.get("force_send", false)?;
        let raise_exception: bool = p.get("raise_exception", false)?;
        let email_values: Option<Object> = p.opt("email_values")?;
        let email_layout_xmlid: Option<String> = p.opt("email_layout_xmlid")?;
        p.done()?;
        // Grant access to send_mail only if access to related document
        recs.ensure_one()?;
        // Python: `return self.send_mail_batch([res_id], ...)[0].id`
        let mails = send_mail_batch_impl(
            recs,
            &[res_id],
            force_send,
            raise_exception,
            email_values,
            email_layout_xmlid.as_deref(),
        )
        .await?;
        let first = mails.slice(0, Some(1));
        Ok(Ret::Value(id_or_false(&first)?))
    }
}

method! {
    /// `send_mail_batch(self, res_ids, force_send=False, raise_exception=False,
    /// email_values=None, email_layout_xmlid=False)` (mail_template.py:729):
    /// Generates new mail.mails. Batch version of 'send_mail'.
    ///
    /// :param list res_ids: IDs of modelrecords on which template will be rendered
    ///
    /// :returns: newly created mail.mail
    pub(crate) async fn send_mail_batch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        let force_send: bool = p.get("force_send", false)?;
        let raise_exception: bool = p.get("raise_exception", false)?;
        let email_values: Option<Object> = p.opt("email_values")?;
        let email_layout_xmlid: Option<String> = p.opt("email_layout_xmlid")?;
        p.done()?;
        let mails = send_mail_batch_impl(
            recs,
            &res_ids,
            force_send,
            raise_exception,
            email_values,
            email_layout_xmlid.as_deref(),
        )
        .await?;
        Ok(Ret::Records(mails))
    }
}

/// The body of `send_mail_batch` (mail_template.py:729).
#[allow(clippy::too_many_arguments)]
async fn send_mail_batch_impl(
    recs: &Records,
    res_ids: &[i64],
    force_send: bool,
    raise_exception: bool,
    email_values: Option<Object>,
    email_layout_xmlid: Option<&str>,
) -> OdooResult<Records> {
    // Grant access to send_mail only if access to related document
    recs.ensure_one()?;
    // Python: `self._send_check_access([res_id for res_id in res_ids if res_id])`
    send_check_access_impl(recs, res_ids).await?;
    // Python: `email_values = self._prepare_custom_email_values(email_values)`
    let email_values = prepare_custom_email_values_impl(recs, email_values.unwrap_or_default()).await?;
    let sending_email_layout_xmlid = match email_layout_xmlid {
        Some(layout) if !layout.is_empty() => layout.to_string(),
        _ => recs.get("email_layout_xmlid").await?.to_string(),
    };
    let sending_email_layout_xmlid = if sending_email_layout_xmlid == "None" || sending_email_layout_xmlid == "False" {
        String::new()
    } else {
        sending_email_layout_xmlid
    };

    let mails_sudo = recs.model("mail.mail").sudo(true);
    // be sure to not have 0, as otherwise no iteration is done
    // Python: `batch_size = self.env['ir.config_parameter'].sudo().get_int('mail.batch_size') or 50`
    let batch_size = into_value(
        recs.model("ir.config_parameter")
            .sudo(true)
            .call("get_int", &[v!("mail.batch_size")], &Object::new())
            .await?,
    )
    .to_i64()
    .unwrap_or(0);
    let batch_size = if batch_size != 0 { batch_size } else { 50 };
    let model = recs.get("model").await?;
    let record_model = recs.env().model(model.as_str().unwrap_or_default());
    // Python: `record_ir_model = self.env['ir.model']._get(self.model)`
    let record_ir_model = ret_records(
        recs.model("ir.model").call("_get", &[model.clone()], &Object::new()).await?,
        &recs.model("ir.model"),
        "ir.model._get",
    )?;

    let mut mails_sudo = mails_sudo;
    // Python: `for res_ids_chunk in tools.split_every(batch_size, res_ids)`
    for res_ids_chunk in odoo_tools::misc::split_every(batch_size as usize, res_ids.to_vec()) {
        // Python: `res_ids_values = self._generate_template(res_ids_chunk, (...))`
        let mut res_ids_values = Object::new();
        super::generate::generate_template_impl(
            recs,
            &res_ids_chunk,
            &[
                "attachment_ids".to_string(),
                "auto_delete".to_string(),
                "body_html".to_string(),
                "email_cc".to_string(),
                "email_from".to_string(),
                "email_to".to_string(),
                "mail_server_id".to_string(),
                "model".to_string(),
                "partner_to".to_string(),
                "partner_cc".to_string(),
                "reply_to".to_string(),
                "report_template_ids".to_string(),
                "res_id".to_string(),
                "scheduled_date".to_string(),
                "subject".to_string(),
            ],
            false,
            false,
            &mut res_ids_values,
        )
        .await?;

        // get record in batch to use the prefetch
        // Python: `prefetch_ids = [res_id for res_id in res_ids_chunk if res_id]`
        let prefetch_ids: Vec<Id> =
            res_ids_chunk.iter().filter(|res_id| **res_id != 0).map(|res_id| Id::Db(*res_id)).collect();
        let _records = record_model.browse(prefetch_ids.clone());
        let mut attachments_list: Vec<Value> = Vec::new();

        // lang and company is used for rendering layout
        let mut res_ids_langs: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
        let mut res_ids_companies: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
        if !sending_email_layout_xmlid.is_empty() {
            if recs.get("lang").await?.is_truthy() {
                // Python: `res_ids_langs = self._render_lang(res_ids_chunk)` — the
                // result travels as `{str(res_id): lang}`.
                let langs = ret_object(
                    recs.call("_render_lang", &[ids_value(&res_ids_chunk)?], &Object::new()).await?,
                    "_render_lang",
                )?;
                for (key, lang) in &langs {
                    if let (Ok(res_id), Some(lang)) = (key.parse::<i64>(), lang.as_str()) {
                        res_ids_langs.insert(res_id, lang.to_string());
                    }
                }
            }
            // Python: `res_ids_companies = records._mail_get_companies(default=self.env.company)`
            // — the default company travels as its id; the result reads as
            // `{str(res_id): company_id}` (see the status file).
            let default_company = recs.env().company().await?;
            let companies = ret_object(
                record_model
                    .browse(prefetch_ids.clone())
                    .call("_mail_get_companies", &[], &vals! {"default": id_or_false(&default_company)?})
                    .await?,
                "_mail_get_companies",
            )?;
            for (key, company_id) in &companies {
                if let Ok(res_id) = key.parse::<i64>() {
                    res_ids_companies.insert(res_id, company_id.to_i64().unwrap_or(0));
                }
            }
        }

        let mut values_list: Vec<Object> = Vec::with_capacity(res_ids_chunk.len());
        for res_id in &res_ids_chunk {
            // special case: use empty record when res_id is False
            let record = if *res_id != 0 {
                record_model.browse(vec![Id::Db(*res_id)])
            } else {
                record_model.browse(())
            };
            // Python: `values = res_ids_values[record.id]`
            let mut values = res_ids_values
                .get(&super::res_id_key(*res_id))
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("missing rendered values for res_id {res_id}")))?;
            // Python: `values['recipient_ids'] = [(4, pid) for pid in (values.get('partner_ids') or [])]`
            values.insert(
                "recipient_ids".to_string(),
                link_commands(values.get("partner_ids")),
            );
            values.insert(
                "recipient_cc_ids".to_string(),
                link_commands(values.get("partner_cc_ids")),
            );
            values.insert(
                "attachment_ids".to_string(),
                link_commands(values.get("attachment_ids")),
            );
            // Python: `values.update(email_values)`
            for (key, value) in &email_values {
                values.insert(key.clone(), value.clone());
            }

            // delegate attachments after creation due to ACL check
            // Python: `attachments_list.append(values.pop('attachments', []))`
            attachments_list.push(values.shift_remove("attachments").unwrap_or(v!([])));

            // add a protection against void email_from
            // Python: `if 'email_from' in values and not values.get('email_from'): values.pop('email_from')`
            if values.contains_key("email_from") && !values.get("email_from").is_some_and(Value::is_truthy) {
                values.shift_remove("email_from");
            }

            // encapsulate body
            if sending_email_layout_xmlid.is_empty() {
                // Python: `values['body'] = values['body_html']; continue`
                let body_html = values.get("body_html").cloned().unwrap_or(Value::Bool(false));
                values.insert("body".to_string(), body_html);
                values_list.push(values);
                continue;
            }

            // Python: `lang = res_ids_langs.get(record.id) or self.env.lang`
            let env_lang = recs.env().lang().await?.unwrap_or_default();
            let lang = res_ids_langs
                .get(res_id)
                .cloned()
                .filter(|lang| !lang.is_empty())
                .unwrap_or(env_lang);
            // Python: `company = res_ids_companies.get(record.id) or self.env.company`
            let company = match res_ids_companies.get(res_id).filter(|id| **id != 0) {
                Some(company_id) => recs.env().model("res.company").browse(*company_id),
                None => recs.env().company().await?,
            };
            // Python: `model_lang = record_ir_model.with_context(lang=lang)`
            let model_lang = record_ir_model.with_context(vals! {"lang": Value::from(lang.as_str())});
            let model_description = model_lang.get("display_name").await?;
            // Python: `self_lang = self.with_context(lang=lang)`
            let self_lang = recs.with_context(vals! {"lang": Value::from(lang.as_str())});
            // Python: `values['body_html'] = self_lang._render_encapsulate(
            //     sending_email_layout_xmlid, values['body_html'],
            //     add_context={'company': company, 'model_description': model_lang.display_name},
            //     context_record=record_lang)` — the company travels as its id
            // and the record as its ids (recordsets cannot cross the `Value`
            // boundary; see the status file).
            let body_html = values.get("body_html").cloned().unwrap_or(Value::Bool(false));
            let encapsulated = ret_value(
                self_lang
                    .call(
                        "_render_encapsulate",
                        &[Value::from(sending_email_layout_xmlid.as_str()), body_html],
                        &vals! {
                            "add_context": vals! {
                                "company": id_or_false(&company)?,
                                "model_description": model_description,
                            },
                            "context_record": rec_ids_value(&record)?,
                        },
                    )
                    .await?,
                "_render_encapsulate",
            )?;
            values.insert("body_html".to_string(), encapsulated);
            let body_html = values.get("body_html").cloned().unwrap_or(Value::Bool(false));
            values.insert("body".to_string(), body_html);
            values_list.push(values);
        }

        // Python: `mails = self.env['mail.mail'].sudo().create(values_list)`
        let mails = ret_records(
            recs.model("mail.mail")
                .sudo(true)
                .call(
                    "create",
                    &[Value::from_vec(values_list.into_iter().map(Value::Object).collect::<Vec<_>>())],
                    &Object::new(),
                )
                .await?,
            &recs.model("mail.mail"),
            "mail.mail.create()",
        )?;

        // manage attachments
        for (mail, attachments) in mails.iter().zip(attachments_list.iter()) {
            if !attachments.is_truthy() {
                continue;
            }
            // Python: `attachments_values = [
            //     (0, 0, {'name': name, 'raw': content, 'type': 'binary',
            //             'res_model': 'mail.message', 'res_id': mail.mail_message_id.id})
            //     for (name, content) in attachments]`
            let mail_message_id = mail.get("mail_message_id").await?;
            let mut attachments_values = Vec::new();
            for attachment in attachments.as_slice().unwrap_or_default() {
                let parts = attachment
                    .as_slice()
                    .ok_or_else(|| OdooError::internal("template attachments must be (name, content) pairs"))?;
                attachments_values.push(v!([
                    0,
                    0,
                    vals! {
                        "name": parts.first().cloned().unwrap_or(Value::Bool(false)),
                        "raw": parts.get(1).cloned().unwrap_or(Value::Bool(false)),
                        "type": "binary",
                        "res_model": "mail.message",
                        "res_id": mail_message_id.clone(),
                    }
                ]));
            }
            // Python: `mail.with_context(default_type=None).write({'attachment_ids': attachments_values})`
            mail.with_context(vals! {"default_type": null})
                .write(vals! {"attachment_ids": Value::from_vec(attachments_values)})
                .await?;
        }

        // Python: `mails_sudo += mails`
        mails_sudo = mails_sudo.concat_one(&mails)?;
    }

    // Python: `if force_send: mails_sudo.send(raise_exception=raise_exception)`
    if force_send {
        mails_sudo.call("send", &[], &vals! {"raise_exception": raise_exception}).await?;
    }
    // Python: `return mails_sudo`
    Ok(mails_sudo)
}

/// The `(4, id)` link commands built from an ids value (`values.get('partner_ids') or []`).
fn link_commands(ids: Option<&Value>) -> Value {
    let ids = ids.filter(|ids| ids.is_truthy()).and_then(Value::as_slice);
    Value::from_vec(
        ids.unwrap_or_default()
            .iter()
            .map(|id| v!([4, id.clone()]))
            .collect::<Vec<_>>(),
    )
}

/// The res_ids of a dynamic call as the ids value.
fn ids_value(res_ids: &[i64]) -> OdooResult<Value> {
    Ok(Value::from_vec(res_ids.iter().map(|res_id| Value::Int(*res_id)).collect::<Vec<_>>()))
}

method! {
    /// `_prepare_custom_email_values(self, email_values)` (mail_template.py:843):
    /// Prepare the custom values for `mail.mail`.
    pub(crate) async fn _prepare_custom_email_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_values: Option<Object> = p.opt("email_values")?;
        p.done()?;
        let email_values = prepare_custom_email_values_impl(recs, email_values.unwrap_or_default()).await?;
        Ok(Ret::Value(Value::Object(email_values)))
    }
}

/// The body of `_prepare_custom_email_values` (mail_template.py:843).
async fn prepare_custom_email_values_impl(recs: &Records, mut email_values: Object) -> OdooResult<Object> {
    // Python: `mail_fields = self.env['mail.mail']._fields` — the composed
    // class fields of mail.mail (this port's other unit; the registry has
    // them).
    let mail_fields = recs.env().registry().get_model("mail.mail")?.fields.clone();
    // linking existing one2many records would steal them from their current parent
    // Python: `invalid_keys = {key for key, value in email_values.items()
    //     if (value and key == 'model' and 'res_id' not in email_values)
    //     or (key in mail_fields and mail_fields[key].type == 'one2many')}`
    let mut invalid_keys: Vec<String> = Vec::new();
    for (key, value) in &email_values {
        let invalid = (value.is_truthy() && key == "model" && !email_values.contains_key("res_id"))
            || (mail_fields.contains_key(key)
                && mail_fields.get(key).is_some_and(|field| field.ty == FieldType::One2many));
        if invalid {
            invalid_keys.push(key.clone());
        }
    }
    if !invalid_keys.is_empty() {
        // Python: `_logger.warning("Removed invalid email values: %s", invalid_keys)`
        log::warn!(
            target: super::LOGGER_NAME,
            "Removed invalid email values: {}",
            Value::from_vec(invalid_keys.iter().map(|key| Value::from(key.as_str())).collect::<Vec<_>>()).py_repr(),
        );
        for key in &invalid_keys {
            email_values.shift_remove(key);
        }
    }
    // Python: `message_id = email_values.get('mail_message_id'); if message_id: ...`
    if let Some(message_id) = email_values.get("mail_message_id").and_then(Value::to_i64) {
        let message = recs.env().model("mail.message").browse(message_id).exists().await?;
        let no_write = message.is_empty() || !message.has_access("write").await?;
        if no_write {
            // Python: `_logger.warning("Removed email values mail_message_id: no write access on %s", message_id)`
            log::warn!(
                target: super::LOGGER_NAME,
                "Removed email values mail_message_id: no write access on {message_id}"
            );
            email_values.shift_remove("mail_message_id");
        }
    }
    if let Some(res_id) = email_values.get("res_id").and_then(Value::to_i64).filter(|res_id| *res_id != 0) {
        // Python: `model = email_values.get('model') or self.model`
        let model = match email_values.get("model").and_then(Value::as_str).filter(|model| !model.is_empty()) {
            Some(model) => model.to_string(),
            None => recs.get("model").await?.to_string(),
        };
        if !has_post_access_impl(recs, &model, res_id).await? {
            // Python: `_logger.warning("Removed email values model and res_id: no post access on %s", res_id)`
            log::warn!(
                target: super::LOGGER_NAME,
                "Removed email values model and res_id: no post access on {res_id}"
            );
            email_values.shift_remove("model");
            email_values.shift_remove("res_id");
        }
    }
    // check many2many fields
    let keys: Vec<String> = email_values.keys().cloned().collect();
    for fname in keys {
        let Some(field) = mail_fields.get(&fname) else { continue };
        if field.ty != FieldType::Many2many {
            continue;
        }
        let Some(commands_value) = email_values.get(&fname).cloned() else { continue };
        let mut command_ids: Vec<i64> = Vec::new();
        // CLEAR / SET replace the current records (e.g. of an existing mail_message_id)
        let mut replace = false;
        // Python: `if isinstance(commands, models.BaseModel): commands = commands.ids` —
        // over the `Value` boundary a recordset arrives as its ids (an int or
        // a list), already covered below.
        let commands: Vec<Value> = match &commands_value {
            Value::Int(_) => vec![commands_value.clone()],
            items @ (Value::Array(_) | Value::Tuple(_)) => items.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
            _ => Vec::new(),
        };
        for command in &commands {
            if let Some(id) = command.as_i64() {
                // Python: `if isinstance(command, int): command_ids.append(command)`
                command_ids.push(id);
                continue;
            }
            let Some(parts) = command.as_slice() else {
                log::warn!(
                    target: super::LOGGER_NAME,
                    "Removed invalid command {} from email values {}",
                    command.py_repr(),
                    fname,
                );
                continue;
            };
            let head = parts.first().and_then(Value::to_i64).unwrap_or(-1);
            if head == 4 {
                // Python: `elif command[0] == Command.LINK: command_ids.append(command[1])`
                if let Some(id) = parts.get(1).and_then(Value::to_i64) {
                    command_ids.push(id);
                }
            } else if head == 5 {
                // Python: `elif command[0] == Command.CLEAR: command_ids = []; replace = True`
                command_ids.clear();
                replace = true;
            } else if head == 6 {
                // Python: `elif command[0] == Command.SET: command_ids = list(command[2]); replace = True`
                command_ids = parts
                    .get(2)
                    .and_then(Value::as_slice)
                    .map(|ids| ids.iter().filter_map(Value::to_i64).collect::<Vec<_>>())
                    .unwrap_or_default();
                replace = true;
            } else if field.comodel() == Some("ir.attachment") && head == 0 {
                // Python: `elif field.comodel_name == 'ir.attachment' and command[0] == Command.CREATE:
                //              command_ids.append(self.env['ir.attachment'].create(command[2]).id)`
                let attachment_vals = parts.get(2).and_then(Value::as_object).cloned().unwrap_or_default();
                let attachment = ret_records(
                    recs.env()
                        .model("ir.attachment")
                        .call("create", &[Value::Object(attachment_vals)], &Object::new())
                        .await?,
                    &recs.env().model("ir.attachment"),
                    "ir.attachment.create()",
                )?;
                command_ids.push(db_id(&attachment.id()?)?);
            } else {
                log::warn!(
                    target: super::LOGGER_NAME,
                    "Removed invalid command {} from email values {}",
                    head,
                    fname,
                );
            }
        }
        // Python: `if field.comodel_name == 'ir.attachment' and not self.env.su:`
        if field.comodel() == Some("ir.attachment") && !recs.env().su() {
            let allowed = recs
                .env()
                .model("ir.attachment")
                .browse(command_ids.clone())
                .filtered_access("read")
                .await?
                .int_ids()?;
            let forbidden: Vec<i64> = command_ids.iter().filter(|id| !allowed.contains(id)).copied().collect();
            if !forbidden.is_empty() {
                // Python: `_logger.warning("Removed inaccessible attachments %s from email values %s", ...)
                log::warn!(
                    target: super::LOGGER_NAME,
                    "Removed inaccessible attachments {} from email values {}",
                    Value::from_vec(forbidden.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()).py_repr(),
                    fname,
                );
                command_ids.retain(|id| allowed.contains(id));
            }
        }
        // Python: `email_values[fname] = [Command.set(command_ids)] if replace
        //              else [Command.link(id_) for id_ in command_ids]`
        let set_command = v!([6, 0, Value::from_vec(command_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>())]);
        let new_value = if replace {
            v!([set_command])
        } else {
            Value::from_vec(command_ids.iter().map(|id| v!([4, *id])).collect::<Vec<_>>())
        };
        email_values.insert(fname, new_value);
    }
    Ok(email_values)
}

method! {
    /// `_has_post_access(self, model_name, res_id)` (mail_template.py:901):
    /// Check if the current user can post a message on the given document.
    pub(crate) async fn _has_post_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let res_id: i64 = p.get("res_id", 0)?;
        p.done()?;
        Ok(Ret::Value(Value::from(has_post_access_impl(recs, &model_name, res_id).await?)))
    }
}

/// The body of `_has_post_access` (mail_template.py:901).
async fn has_post_access_impl(recs: &Records, model_name: &str, res_id: i64) -> OdooResult<bool> {
    // Python: `if model_name not in self.env: return False`
    if !recs.env().contains_model(model_name) {
        return Ok(false);
    }
    // Python: `document = self.env[model_name].browse(res_id).exists()`
    let document = recs.env().model(model_name).browse(res_id).exists().await?;
    if document.is_empty() {
        return Ok(false);
    }
    // Python: `for domain, operation in document.sudo()._mail_get_operation_for_mail_message_operation('create'):`
    // — the pairs travel as `[[legacy_domain, operation], ...]` (the
    // convention documented by the mail_message unit).
    let pairs = into_value(
        document
            .sudo(true)
            .call("_mail_get_operation_for_mail_message_operation", &[v!("create")], &Object::new())
            .await?,
    );
    for pair in pairs.as_slice().unwrap_or_default() {
        let Some(parts) = pair.as_slice() else {
            return Err(OdooError::internal(
                "_mail_get_operation_for_mail_message_operation entries must be pairs",
            ));
        };
        let domain = Domain::new_internal(
            parts.first().ok_or_else(|| OdooError::internal("KeyError: 0"))?,
        )?;
        let Some(operation) = parts.get(1).and_then(Value::as_str) else {
            return Err(OdooError::internal("KeyError: 1"));
        };
        // Python: `if document.sudo().filtered_domain(domain): return document.has_access(operation)`
        if !document.sudo(true).filtered_domain(&domain).await?.is_empty() {
            return Ok(document.has_access(operation).await?);
        }
    }
    Ok(false)
}

method! {
    /// `_has_unsafe_expression_template_qweb(self, source, model, fname=None)`
    /// (mail_template.py:917).
    pub(crate) async fn _has_unsafe_expression_template_qweb(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let source: Value = p.get("source", Value::Null)?;
        let model: String = p.get("model", String::new())?;
        let fname: Option<String> = p.opt("fname")?;
        p.done()?;
        // Python: `if self._expression_is_default(source, model, fname): return False`
        if expression_is_default_impl(recs, &source, &model, fname.as_deref()).await? {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // Python: `return super()._has_unsafe_expression_template_qweb(...)`
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_has_unsafe_expression_template_inline_template(self, source, model,
    /// fname=None)` (mail_template.py:922).
    pub(crate) async fn _has_unsafe_expression_template_inline_template(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let source: Value = p.get("source", Value::Null)?;
        let model: String = p.get("model", String::new())?;
        let fname: Option<String> = p.opt("fname")?;
        p.done()?;
        // Python: `if self._expression_is_default(source, model, fname): return False`
        if expression_is_default_impl(recs, &source, &model, fname.as_deref()).await? {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // Python: `return super()._has_unsafe_expression_template_inline_template(...)`
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_expression_is_default(self, source, model, fname)` (mail_template.py:927).
    pub(crate) async fn _expression_is_default(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let source: Value = p.get("source", Value::Null)?;
        let model: String = p.get("model", String::new())?;
        let fname: Option<String> = p.opt("fname")?;
        p.done()?;
        Ok(Ret::Value(Value::from(
            expression_is_default_impl(recs, &source, &model, fname.as_deref()).await?,
        )))
    }
}

/// The body of `_expression_is_default` (mail_template.py:927).
async fn expression_is_default_impl(
    recs: &Records,
    source: &Value,
    model: &str,
    fname: Option<&str>,
) -> OdooResult<bool> {
    // Python: `if not fname or not model: return False`
    let Some(fname) = fname.filter(|fname| !fname.is_empty()) else {
        return Ok(false);
    };
    if model.is_empty() {
        return Ok(false);
    }
    // Python: `Model = self.env[model]; model_defaults = hasattr(Model,
    //              '_mail_template_default_values') and Model._mail_template_default_values() or {}`
    let model_defaults = if has_method(&recs.env().model(model), "_mail_template_default_values") {
        ret_object(
            recs.env().model(model).call("_mail_template_default_values", &[], &Object::new()).await?,
            "_mail_template_default_values",
        )?
    } else {
        Object::new()
    };
    // Python: `return source == model_defaults.get(fname)`
    Ok(model_defaults
        .get(fname)
        .map(|default| default.py_eq(source))
        .unwrap_or(false))
}
