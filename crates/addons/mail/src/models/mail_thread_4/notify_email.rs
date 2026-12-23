//! The email rendering values of `mail.thread` (`mail_thread.py:3892-4151`):
//! the rendering context of the notification layout, the layout rendering
//! itself, and the mail.mail / mail.notification values of the email
//! notifications.
//!
//! The recordsets Python puts inside `render_values` (`message`, `record`,
//! `company`, `subtype`, `author_user`) travel as the `(model_name, [ids])`
//! tuples of the dynamic-call boundary; the `is_html_empty` function value of
//! the Python context is dropped (see the status file).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{id_value, message_of_value, recs_parts_of_value, recs_value, ret_value};
use super::textwrap::shorten;

/// `_CUSTOMER_HEADERS_LIMIT_COUNT = 50` (mail_thread.py:151): the local copy
/// of the class attribute the mail_thread unit keeps as
/// `MailThread::CUSTOMER_HEADERS_LIMIT_COUNT` (unit crates cannot name each
/// other; the integrator deduplicates).
pub(crate) const CUSTOMER_HEADERS_LIMIT_COUNT: usize = 50;

method! {
    /// `_notify_by_email_prepare_rendering_context(self, message,
    /// model_description=False, force_email_company=False,
    /// force_email_lang=False, force_header=False, force_footer=False,
    /// force_record_name=False)` (mail_thread.py:3892): prepare rendering
    /// context for notification email.
    ///
    /// Signature: if asked a default signature is computed based on author.
    /// Either it has an user and we use the user's signature. Either we do not
    /// find any user and we compute a default one based on the author's name.
    ///
    /// Company: either there is one defined on the record (company_id field
    /// set with a value), either we use env.company. A new parameter allows to
    /// force its value.
    ///
    /// Lang: when calling this method, ``_fallback_lang`` should already been
    /// called, or a lang set in context with another way. A wild guess is done
    /// based on templates to try to retrieve the recipient's language when a
    /// flow like "send by email" is performed. Lang is used to try to have the
    /// notification layout in the same language as the email content. A new
    /// parameter allows to force its value.
    ///
    /// :return: dictionary of values used when rendering notification layout
    ///     (the recordsets as `(model, ids)` tuples, `is_html_empty` dropped —
    ///     see the status file).
    pub async fn _notify_by_email_prepare_rendering_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let model_description: Value = p.get("model_description", Value::Bool(false))?;
        let force_email_company: Value = p.get("force_email_company", Value::Bool(false))?;
        let force_email_lang: Value = p.get("force_email_lang", Value::Bool(false))?;
        let force_header: Value = p.get("force_header", Value::Bool(false))?;
        let force_footer: Value = p.get("force_footer", Value::Bool(false))?;
        let force_record_name: Value = p.get("force_record_name", Value::Bool(false))?;
        p.done()?;
        let message = message_of_value(recs, &message_value);

        let env_lang = recs.env().lang().await?;
        let lang = match &force_email_lang {
            Value::Str(code) if !code.is_empty() => Some(code.clone()),
            truthy if truthy.is_truthy() => Some(truthy.to_string()),
            _ => env_lang,
        };
        let record_wlang = match &lang {
            Some(code) => recs.with_context(vals! {"lang": code.clone()}),
            None => recs.with_context(vals! {"lang": null}),
        };

        // author / signature
        let author = message.recs("author_id").await?;
        let author_user = author.recs("main_user_id").await?;
        let mut signature = String::new();
        let mut email_add_signature = Value::Bool(false);
        if !author_user.is_empty() {
            email_add_signature = message.get("email_add_signature").await?;
            if email_add_signature.is_truthy() {
                // Markup('<div>-- <br/>%s</div>') % author_user.signature — a
                // plain string in the port
                signature =
                    format!("<div>-- <br/>{}</div>", author_user.get("signature").await?.to_string());
            }
        }

        // company = force_email_company or (record_wlang.company_id.sudo() if
        // (record_wlang and 'company_id' in record_wlang and
        // record_wlang.company_id) else record_wlang.env.company)
        let env_company = record_wlang.env().company().await?;
        let has_company_field = recs.contains_field("company_id");
        let company = if force_email_company.is_truthy() {
            force_email_company.clone()
        } else if has_company_field {
            let company_id = record_wlang.recs("company_id").await?;
            if !record_wlang.is_empty() && !company_id.is_empty() {
                recs_value(&company_id.sudo(true))?
            } else {
                recs_value(&env_company)?
            }
        } else {
            recs_value(&env_company)?
        };

        // website_url
        let company_recs = match recs_parts_of_value(&company)? {
            Some((model, ids)) => {
                recs.env().model(&model).browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>())
            }
            None => recs.env().model("res.company"),
        };
        let website = company_recs.get("website").await?;
        let website_url = if website.is_truthy() {
            let website = website.to_string();
            let lowered = website.to_lowercase();
            if lowered.starts_with("http:") || lowered.starts_with("https:") {
                Value::from(website)
            } else {
                v!(format!("http://{website}"))
            }
        } else {
            Value::Bool(false)
        };

        // record, model
        let mut model_description = model_description;
        if !model_description.is_truthy() {
            let message_model = message.get("model").await?;
            model_description = ret_value(
                record_wlang.call("_get_model_description", &[message_model], &Object::new()).await?,
                "_get_model_description",
            )?;
        }
        let message_wlang = match &lang {
            Some(code) => message.with_context(vals! {"lang": code.clone()}),
            None => message.with_context(vals! {"lang": null}),
        };
        let record_name_value = match force_record_name.is_truthy() {
            true => force_record_name.clone(),
            false => message_wlang.get("record_name").await?,
        };
        let record_name_text =
            if record_name_value.is_truthy() { record_name_value.to_string() } else { String::new() };
        // textwrap.shorten(force_record_name or message...record_name or '',
        // width=100, placeholder='...')
        let record_name = shorten(&record_name_text, 100, "...")?;

        let subtype_id = id_value(&message.recs("subtype_id").await?)?;
        let mt_comment_id = ret_value(
            recs.env().model("ir.model.data").call("_xmlid_to_res_id", &[v!("mail.mt_comment")], &Object::new()).await?,
            "ir.model.data._xmlid_to_res_id",
        )?;
        let is_discussion = subtype_id.py_eq(&mt_comment_id);

        let subtitles = match recs.env().context().get("email_notification_subtitles") {
            Some(subs) => Value::from_vec(
                subs.as_slice().unwrap_or_default().iter().map(Value::to_string).map(Value::from).collect::<Vec<_>>(),
            ),
            None => v!([record_name.clone()]),
        };

        // the context-or-parameter `or`s of the display switches
        let force_header_out = match recs.env().context().get("email_notification_force_header") {
            Some(value) if value.is_truthy() => true,
            _ => force_header.is_truthy(), // force displaying the email header
        };
        let force_footer_out = match recs.env().context().get("email_notification_force_footer") {
            Some(value) if value.is_truthy() => true,
            _ => force_footer.is_truthy(), // force displaying the email footer
        };

        Ok(Ret::Value(v!({
            // message
            "is_discussion": is_discussion,
            "message": recs_value(&message)?,
            "subtype": recs_value(&message.recs("subtype_id").await?)?,
            // record
            "model_description": model_description,
            "record": recs_value(&record_wlang)?,
            "record_name": record_name,
            "subtitles": subtitles,
            // user / environment
            "author_user": recs_value(&author_user)?, // User who sends the message
            "company": company,
            "email_add_signature": email_add_signature,
            "lang": lang.clone().map(Value::from).unwrap_or(Value::Null),
            // getattr(self, '_partner_unfollow_enabled', False) — no model
            // class-attribute store in the port yet (see the status file)
            "show_unfollow": false,
            "signature": signature,
            "website_url": website_url,
            // display
            "email_notification_force_header": force_header_out,
            "email_notification_force_footer": force_footer_out,
            "email_notification_allow_header": recs.env().context().get("email_notification_allow_header").cloned().unwrap_or(v!(true)),
            "email_notification_allow_footer": recs.env().context().get("email_notification_allow_footer").cloned().unwrap_or(Value::Bool(false)),
            "subtitles_highlight_index": recs.env().context().get("email_notification_subtitles_highlight_index").cloned().unwrap_or(v!(0)),
        })))
    }
}

method! {
    /// `_notify_by_email_render_layout(self, message, recipients_group,
    /// render_values=None)` (mail_thread.py:3994): renders the email layout
    /// for a given recipients group which encapsulate the message body.
    ///
    /// :param message: <mail.message> record being notified (its ids across
    ///   the dynamic-call boundary).
    /// :param recipients_group: a dict containing data for the recipients,
    ///   see @ _notify_get_recipients_groups;
    /// :param render_values: values to render the notification layout;
    ///
    /// At this point expected values are
    ///   render_values: company, is_discussion, lang, message,
    ///                  model_description, record, record_name, signature,
    ///                  subtype, tracking_values, website_url
    ///   recipients_group: active, button_access, has_button_access,
    ///                     notification_group_name, recipients
    ///
    /// :return: rendered complete layout
    pub async fn _notify_by_email_render_layout(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_group: Value = p.get("recipients_group", Value::Null)?;
        let render_values: Option<Value> = p.opt("render_values")?;
        p.done()?;
        let mut render_values_obj = match render_values {
            Some(Value::Object(values)) => values,
            _ => Object::new(),
        };
        let message = message_of_value(recs, &message_value);

        let layout_xmlid = message.get("email_layout_xmlid").await?;
        let template_xmlid = if layout_xmlid.is_truthy() {
            layout_xmlid.to_string()
        } else {
            "mail.mail_notification_layout".to_string()
        };

        if render_values_obj.contains_key("subtitles") {
            let subs = render_values_obj.get("subtitles").cloned().unwrap_or(Value::Bool(false));
            render_values_obj.insert(
                "subtitles".to_string(),
                Value::from_vec(
                    subs.as_slice().unwrap_or_default().iter().map(Value::to_string).map(Value::from).collect::<Vec<_>>(),
                ),
            );
        }

        // render_values = {**render_values, **recipients_group}
        if let Value::Object(group) = &recipients_group {
            for (key, value) in group {
                render_values_obj.insert(key.clone(), value.clone());
            }
        }
        let lang_value = render_values_obj.get("lang").cloned().unwrap_or(Value::Bool(false));
        let lang_kw = if lang_value.is_truthy() {
            lang_value
        } else {
            match recs.env().lang().await? {
                Some(code) => v!(code),
                None => Value::Null,
            }
        };
        let mut mail_body = ret_value(
            recs.env()
                .model("ir.qweb")
                .call(
                    "_render",
                    &[v!(template_xmlid.clone()), Value::Object(render_values_obj)],
                    &vals! {
                        "minimal_qcontext": true,
                        "raise_if_not_found": false,
                        "lang": lang_kw,
                    },
                )
                .await?,
            "ir.qweb._render",
        )?;
        if !mail_body.is_truthy() {
            log::warn!(
                target: "odoo.addons.mail.models.mail_thread",
                "QWeb template {template_xmlid} not found or is empty when sending notification emails. Sending without layouting."
            );
            mail_body = message.get("body").await?;
        }
        let base_url = recs.get_base_url().await?;
        Ok(Ret::Value(ret_value(
            recs.env()
                .model("mail.render.mixin")
                .call("_replace_local_links", &[mail_body, v!(base_url)], &Object::new())
                .await?,
            "mail.render.mixin._replace_local_links",
        )?))
    }
}

method! {
    /// `_notify_by_email_get_base_mail_values(self, message, recipients_data,
    /// additional_values=None)` (mail_thread.py:4035): return model-specific
    /// and message-related values to be used when creating notification
    /// emails. It serves as a common basis for all notification emails based
    /// on a given message.
    ///
    /// :param message: <mail.message> record being notified (its ids across
    ///   the dynamic-call boundary);
    /// :param recipients_data: list of email recipients data based on
    ///   <res.partner> records formatted using a list of dicts. See
    ///   ``MailThread._notify_get_recipients()``;
    /// :param additional_values: optional additional values to add (ease
    ///   custom calls and inheritance);
    ///
    /// :return: dictionary of values suitable for a <mail.mail> create;
    pub async fn _notify_by_email_get_base_mail_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        let additional_values: Option<Value> = p.opt("additional_values")?;
        p.done()?;
        let message = message_of_value(recs, &message_value);
        let message_sudo = message.sudo(true);

        // mail_subject = message.subject or self._message_compute_subject() or
        // message.record_name — with the hasattr guard
        let mut mail_subject = message.get("subject").await?;
        if !mail_subject.is_truthy()
            && !recs.is_empty()
            && recs.class().method_chain("_message_compute_subject").is_some()
        {
            // hasattr(self, '_message_compute_subject')
            mail_subject =
                ret_value(recs.call("_message_compute_subject", &[], &Object::new()).await?, "_message_compute_subject")?;
        }
        if !mail_subject.is_truthy() {
            mail_subject = message.get("record_name").await?;
        }
        // if mail_subject: ' '.join(mail_subject.splitlines()) — replace new
        // lines by spaces to conform to email headers requirements
        let mail_subject = if mail_subject.is_truthy() {
            Value::from(super::shared::splitlines(&mail_subject.to_string()).join(" "))
        } else {
            mail_subject
        };

        // compute references: set references to parents likely to be sent and
        // add current message just to have a fallback in case replies mess
        // with Messsage-Id in the In-Reply-To (e.g. amazon SES SMTP may
        // replace Message-Id and In-Reply-To refers an internal ID not stored
        // in Odoo)
        let mut ancestors = recs.env().model("mail.message").sudo(true);
        let message_model = message_sudo.get("model").await?;
        let message_res_id = message_sudo.get("res_id").await?;
        if message_model.is_truthy() && message_res_id.is_truthy() {
            ancestors = ancestors
                .search(
                    &v!([
                        v!(["model", "=", message_model]),
                        v!(["res_id", "=", message_res_id]),
                        v!(["id", "!=", id_value(&message_sudo)?]),
                        v!(["subtype_id", "!=", false]), // filters out logs
                        v!(["message_id", "!=", false]), // ignore records that somehow don't have a message_id (non ORM created)
                    ]),
                    0,
                    Some(32), // take 32 last, hoping to find public discussions in it
                    Some("id DESC"),
                )
                .await?;
        }

        // filter out internal messages, to fetch 'public discussion' first
        // history_ancestors = ancestors.sorted(lambda m: (
        //     not m.is_internal and not m.subtype_id.internal,
        //     m.message_type in outgoing_types,
        //     m.message_type not in ('user_notification', 'out_of_office'),
        // ), reverse=True)  # False before True unless reverse
        let outgoing_types = ["comment", "auto_comment", "email", "email_outgoing"];
        let history_ancestors = ancestors
            .sorted_by(
                |m| {
                    Box::pin(async move {
                        let message_type = m.get("message_type").await?.to_string();
                        let is_internal = m.get("is_internal").await?.is_truthy();
                        let subtype_internal = m.recs("subtype_id").await?.get("internal").await?.is_truthy();
                        Ok(Value::Tuple(vec![
                            v!(!is_internal && !subtype_internal),
                            v!(outgoing_types.contains(&message_type.as_str())),
                            v!(!matches!(message_type.as_str(), "user_notification" | "out_of_office")),
                        ]))
                    })
                },
                true,
            )
            .await?;
        // order from oldest to newest
        let ancestors = history_ancestors.slice(0, Some(3)).sorted(Some("id"), false).await?;
        let references = ancestors
            .concat_one(&message_sudo)?
            .mapped("message_id")
            .await?
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        // prepare notification mail values
        let mut base_mail_values = vals! {
            "mail_message_id": id_value(&message)?,
            "references": references,
        };
        let message_subject = message.get("subject").await?;
        if !mail_subject.py_eq(&message_subject) {
            base_mail_values.insert("subject".to_string(), mail_subject);
        }
        if let Some(Value::Object(additional)) = &additional_values {
            for (key, value) in additional {
                base_mail_values.insert(key.clone(), value.clone());
            }
        }

        // prepare headers (as sudo as accessing mail.alias.domain, restricted)
        let mut headers = match base_mail_values.get("headers") {
            Some(Value::Object(headers)) => headers.clone(),
            _ => Object::new(),
        };
        // prepare external emails to modify Msg[To] and enable Reply-All by
        // including external people (aka share partners to notify + emails
        // notified by incoming email (incoming_email_cc and incoming_email_to)
        // that were not transformed into partners to notify
        let mut external_emails_info: Vec<(String, bool)> = Vec::new();
        let mut external_emails_normalized: Vec<String> = Vec::new();
        for r in recipients_data.as_slice().unwrap_or_default() {
            let Some(obj) = r.as_object() else { continue };
            let active = obj.get("active").is_some_and(Value::is_truthy);
            let email = obj.get("email_normalized").and_then(Value::as_str).filter(|email| !email.is_empty());
            let share = obj.get("share").is_some_and(Value::is_truthy);
            if active && email.is_some() && share {
                let email = email.expect("checked above");
                // formataddr((r['name'], r['email_normalized']))
                let name = obj.get("name").map(Value::to_string).unwrap_or_default();
                let formatted = odoo_tools::mail::formataddr((&name, email), "utf-8")?;
                let is_cc = obj.get("is_cc").is_some_and(Value::is_truthy);
                external_emails_info.push((formatted, is_cc));
                external_emails_normalized.push(email.to_string());
            }
        }
        // external_emails_info += list({(email, is_cc) for email, is_cc in
        //     chain(zip(email_split_and_format_normalize(incoming_email_to or
        //     ''), repeat(False)), zip(email_split_and_format_normalize(
        //     incoming_email_cc or ''), repeat(True))) if email_normalize(email)
        //     not in external_emails_normalized}) — the Python set keeps the
        // first-seen order in the port
        let incoming_to = message_sudo.get("incoming_email_to").await?.to_string();
        let incoming_cc = message_sudo.get("incoming_email_cc").await?.to_string();
        let incoming_emails = odoo_tools::mail::email_split_and_format_normalize(&incoming_to)
            .into_iter()
            .map(|email| (email, false))
            .chain(
                odoo_tools::mail::email_split_and_format_normalize(&incoming_cc)
                    .into_iter()
                    .map(|email| (email, true)),
            );
        let mut seen_emails: std::collections::HashSet<(String, bool)> = std::collections::HashSet::new();
        for (formatted, is_cc) in incoming_emails {
            let keep = match odoo_tools::mail::email_normalize(&formatted, false) {
                Some(normalized) => !external_emails_normalized.contains(&normalized),
                None => true, // Python: None not in [strings]
            };
            if keep && seen_emails.insert((formatted.clone(), is_cc)) {
                external_emails_info.push((formatted, is_cc));
            }
        }
        // more than threshold = considered as public record (slide, forum,
        // ...) -> do not leak
        if !external_emails_info.is_empty() && external_emails_info.len() < CUSTOMER_HEADERS_LIMIT_COUNT {
            let to_add: Vec<&str> = external_emails_info
                .iter()
                .filter_map(|(email, is_cc)| if !is_cc { Some(email.as_str()) } else { None })
                .collect();
            let cc_add: Vec<&str> = external_emails_info
                .iter()
                .filter_map(|(email, is_cc)| if *is_cc { Some(email.as_str()) } else { None })
                .collect();
            headers.insert("X-Msg-To-Add".to_string(), v!(to_add.join(",")));
            headers.insert("X-Msg-Cc-Add".to_string(), v!(cc_add.join(",")));
        }
        // sudo: access to mail.alias.domain, restricted
        let alias_domain = message_sudo.recs("record_alias_domain_id").await?;
        if !alias_domain.is_empty() {
            let bounce_email = alias_domain.get("bounce_email").await?;
            if bounce_email.is_truthy() {
                headers.insert("Return-Path".to_string(), bounce_email);
            }
        }
        let headers = ret_value(
            recs.call("_notify_by_email_get_headers", &[], &vals! {"headers": Value::Object(headers)}).await?,
            "_notify_by_email_get_headers",
        )?;
        if headers.is_truthy() {
            // base_mail_values['headers'] = repr(headers)
            base_mail_values.insert("headers".to_string(), v!(headers.py_repr()));
        }
        Ok(Ret::Value(Value::Object(base_mail_values)))
    }
}

method! {
    /// `_notify_by_email_get_final_mail_values(self, recipient_ids,
    /// mail_values, recipient_cc_ids=None, additional_values=None)`
    /// (mail_thread.py:4123): perform final formatting of values to create
    /// notification emails. Basic method just set the recipient partners as
    /// mail_mail recipients. Override to generate other mail values like
    /// email_to or email_cc.
    ///
    /// :param recipient_ids: res.partner IDs to notify in To;
    /// :param mail_values: notification mail values;
    /// :param recipient_cc_ids: res.partner IDs to notify in Cc;
    /// :param additional_values: optional additional values to add (ease
    ///   custom calls and inheritance);
    ///
    /// :return: a new dictionary of values suitable for a <mail.mail> create;
    pub async fn _notify_by_email_get_final_mail_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let recipient_ids: Value = p.get("recipient_ids", Value::Null)?;
        let mail_values: Value = p.get("mail_values", Value::Null)?;
        let recipient_cc_ids: Option<Value> = p.opt("recipient_cc_ids")?;
        let additional_values: Option<Value> = p.opt("additional_values")?;
        p.done()?;
        let mut final_mail_values = match mail_values {
            Value::Object(values) => values,
            _ => Object::new(),
        };
        // final_mail_values['recipient_ids'] = [(4, pid) for pid in recipient_ids]
        let links: Vec<Value> = recipient_ids
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_i64)
            .map(|pid| v!([4, pid]))
            .collect();
        final_mail_values.insert("recipient_ids".to_string(), Value::from_vec(links));
        let cc_links: Vec<Value> = recipient_cc_ids
            .unwrap_or(Value::Bool(false))
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_i64)
            .map(|pid| v!([4, pid]))
            .collect();
        final_mail_values.insert("recipient_cc_ids".to_string(), Value::from_vec(cc_links));
        if let Some(Value::Object(additional)) = additional_values {
            for (key, value) in additional {
                final_mail_values.insert(key.clone(), value.clone());
            }
        }
        Ok(Ret::Value(Value::Object(final_mail_values)))
    }
}

method! {
    /// `_notify_by_email_get_base_notification_values(self, message)`
    /// (mail_thread.py:4144).
    pub async fn _notify_by_email_get_base_notification_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        p.done()?;
        let message = message_of_value(recs, &message_value);
        Ok(Ret::Value(v!({
            "author_id": id_value(&message.recs("author_id").await?)?,
            "is_read": true, // discard Inbox notification
            "mail_message_id": id_value(&message)?,
            "notification_status": "ready",
            "notification_type": "email",
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_customer_headers_limit_constant() {
        // the local copy of _CUSTOMER_HEADERS_LIMIT_COUNT (mail_thread.py:151)
        assert_eq!(CUSTOMER_HEADERS_LIMIT_COUNT, 50);
    }
}
