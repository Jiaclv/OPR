//! Port of `odoo/addons/account/models/account_move_send.py`, the MAIL
//! (lines 168-233) and ATTACHMENTS (lines 235-330) sections (unit
//! account-mdl-account_move_line_tax_details).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;
use odoo_tools::mail::email_split;

use super::shared::{
    browse_arg, call_optional_value, call_value, ids_of_value, ids_value_list, m2o_id_value, origin_id_of,
    rec_ids_value,
};

use super::defaults::or_value;

// ---------------------------------------------------------------------------
// MAIL (account_move_send.py:168-233).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_mail_default_field_value_from_template(self, mail_template, lang, move, field, **kwargs)`
    /// (`@api.model`, account_move_send.py:173).
    pub async fn _get_mail_default_field_value_from_template(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_template_value: Value = p.get("mail_template", Value::Bool(false))?;
        let lang: Value = p.get("lang", Value::Null)?;
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let field: Value = p.get("field", Value::Bool(false))?;
        let (remaining_args, render_kwargs) = p.remaining(); // **kwargs
        if !remaining_args.is_empty() {
            return Err(OdooError::internal(format!(
                "_get_mail_default_field_value_from_template() got {} unexpected positional argument(s)",
                remaining_args.len()
            )));
        }
        if !mail_template_value.is_truthy() {
            return Ok(Ret::None);
        }
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        // mail_template.sudo().with_context(lang=lang)._render_field(field, move.ids, **kwargs)
        let mail_template = browse_arg(recs, "mail.template", &mail_template_value);
        let mut context = Object::new();
        context.insert("lang".to_string(), lang);
        let rendered = call_optional_value(
            mail_template
                .sudo(true)
                .with_context(context)
                .call("_render_field", &[field, ids_value_list(&move_)], &render_kwargs)
                .await?,
        );
        // ... [move._origin.id]
        let origin_id = origin_id_of(&move_).ok_or_else(|| {
            OdooError::internal("KeyError: None (the move has no origin id for mail.template._render_field)")
        })?;
        match rendered.get(&origin_id.to_string()) {
            Some(value) => Ok(Ret::Value(value.clone())),
            None => Err(OdooError::internal(format!(
                "KeyError: {origin_id} (mail.template._render_field returned no value for the move)"
            ))),
        }
    }
}

odoo_orm::method! {
    /// `_get_default_mail_lang(self, move, mail_template)` (`@api.model`,
    /// account_move_send.py:181).
    pub async fn _get_default_mail_lang(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let mail_template_value: Value = p.get("mail_template", Value::Bool(false))?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let move_id = origin_id_of(&move_).or_else(|| move_.ids().first().and_then(|id| id.as_i64()));
        let move_id = move_id.ok_or_else(|| OdooError::internal("the move has no id for mail.template._render_lang"))?;
        // mail_template._render_lang([move.id]).get(move.id)
        let mail_template = browse_arg(recs, "mail.template", &mail_template_value);
        let rendered = call_optional_value(
            mail_template.call("_render_lang", &[v!([move_id])], &Object::new()).await?,
        );
        Ok(Ret::Value(rendered.get(&move_id.to_string()).cloned().unwrap_or(Value::Null)))
    }
}

odoo_orm::method! {
    /// `_get_default_mail_body(self, move, mail_template, mail_lang)`
    /// (`@api.model`, account_move_send.py:185).
    pub async fn _get_default_mail_body(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let mail_template_value: Value = p.get("mail_template", Value::Bool(false))?;
        let mail_lang: Value = p.get("mail_lang", Value::Null)?;
        p.done()?;
        // self._get_mail_default_field_value_from_template(mail_template, mail_lang,
        //         move, 'body_html', options={'post_process': True})
        let mut field_kwargs = Object::new();
        field_kwargs.insert("field".to_string(), v!("body_html"));
        field_kwargs.insert("options".to_string(), vals!({"post_process": true}).into());
        let value = call_optional_value(
            recs
                .call(
                    "_get_mail_default_field_value_from_template",
                    &[mail_template_value, mail_lang, move_value],
                    &field_kwargs,
                )
                .await?,
        );
        Ok(Ret::Value(value))
    }
}

odoo_orm::method! {
    /// `_get_default_mail_subject(self, move, mail_template, mail_lang)`
    /// (`@api.model`, account_move_send.py:195).
    pub async fn _get_default_mail_subject(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let mail_template_value: Value = p.get("mail_template", Value::Bool(false))?;
        let mail_lang: Value = p.get("mail_lang", Value::Null)?;
        p.done()?;
        // self._get_mail_default_field_value_from_template(mail_template, mail_lang,
        //         move, 'subject')
        let mut field_kwargs = Object::new();
        field_kwargs.insert("field".to_string(), v!("subject"));
        let value = call_optional_value(
            recs
                .call(
                    "_get_mail_default_field_value_from_template",
                    &[mail_template_value, mail_lang, move_value],
                    &field_kwargs,
                )
                .await?,
        );
        Ok(Ret::Value(value))
    }
}

odoo_orm::method! {
    /// `_get_default_mail_partner_ids(self, move, mail_template, mail_lang)`
    /// (`@api.model`, account_move_send.py:204): the recipients of the mail.
    /// TDE FIXME: this should use standard composer / template code to be sure
    /// it is aligned with standard recipients management. Todo later.
    pub async fn _get_default_mail_partner_ids(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let mail_template_value: Value = p.get("mail_template", Value::Bool(false))?;
        let mail_lang: Value = p.get("mail_lang", Value::Null)?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let move_ids = rec_ids_value(&move_)?;
        let mail_template = browse_arg(recs, "mail.template", &mail_template_value);
        let company = move_.recs("company_id").await?;
        let partner_model = recs.model("res.partner");
        // partners = self.env['res.partner'].with_company(move.company_id)
        let mut partners = partner_model.with_company(&company).await?;
        let use_default_to = mail_template.get("use_default_to").await?;
        let email_cc: Value;
        let email_to: Value;
        if use_default_to.is_truthy() {
            // defaults = move._message_get_default_recipients()[move.id]
            let move_id = origin_id_of(&move_).or_else(|| move_.ids().first().and_then(|id| id.as_i64()));
            let move_id =
                move_id.ok_or_else(|| OdooError::internal("the move has no id for _message_get_default_recipients"))?;
            let defaults = call_value(move_.call("_message_get_default_recipients", &[], &Object::new()).await?);
            let entry = defaults.get(&move_id.to_string()).ok_or_else(|| {
                OdooError::internal(format!(
                    "KeyError: {move_id} (the move has no default recipients)"
                ))
            })?;
            email_cc = entry
                .get("email_cc")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'email_cc' in the default recipients"))?;
            email_to = entry
                .get("email_to")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'email_to' in the default recipients"))?;
            // partners |= partners.browse(defaults['partner_ids'])
            let default_partner_ids = entry
                .get("partner_ids")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'partner_ids' in the default recipients"))?;
            partners = partners.union_one(&partner_model.browse(ids_of_value(&default_partner_ids)))?;
        } else {
            // if mail_template.email_cc: email_cc = self._get_mail_default_field_value_from_template(...)
            // else: email_cc = ''
            email_cc = if mail_template.get("email_cc").await?.is_truthy() {
                template_field_value(recs, &mail_template_value, &mail_lang, &move_ids, "email_cc").await?
            } else {
                Value::Str(String::new())
            };
            email_to = if mail_template.get("email_to").await?.is_truthy() {
                template_field_value(recs, &mail_template_value, &mail_lang, &move_ids, "email_to").await?
            } else {
                Value::Str(String::new())
            };
        }
        // partners |= move._partner_find_from_emails_single(
        //     tools.email_split(email_cc or '') + tools.email_split(email_to or ''),
        //     no_create=False)
        let mut emails: Vec<Value> = email_split(&or_value(email_cc.clone(), v!("")).to_string())
            .into_iter()
            .map(Value::from)
            .collect();
        emails.extend(email_split(&or_value(email_to, v!("")).to_string()).into_iter().map(Value::from));
        let found_partners = super::shared::call_recs(
            move_.call("_partner_find_from_emails_single", &[Value::from_vec(emails)], &vals!({"no_create": false})).await?,
            &partner_model,
        );
        partners = partners.union_one(&found_partners)?;
        // if not mail_template.use_default_to and (mail_template.partner_to or mail_template.partner_cc):
        if !use_default_to.is_truthy()
            && (mail_template.get("partner_to").await?.is_truthy() || mail_template.get("partner_cc").await?.is_truthy())
        {
            for field in ["partner_to", "partner_cc"] {
                let field_partners =
                    template_field_value(recs, &mail_template_value, &mail_lang, &move_ids, field).await?;
                // partner_ids = mail_template._parse_partner_list_ids(field_partners)
                let partner_ids = call_value(
                    mail_template.call("_parse_partner_list_ids", &[field_partners], &Object::new()).await?,
                );
                // partners |= self.env['res.partner'].sudo().browse(partner_ids).exists()
                let browsed = partner_model
                    .sudo(true)
                    .browse(ids_of_value(&partner_ids))
                    .exists()
                    .await?;
                partners = partners.union_one(&browsed)?;
            }
        }
        // return partners if self.env.context.get('allow_partners_without_mail')
        //         else partners.filtered('email')
        if recs
            .env()
            .context()
            .get("allow_partners_without_mail")
            .is_some_and(|value| value.is_truthy())
        {
            Ok(Ret::Records(partners))
        } else {
            Ok(Ret::Records(partners.filtered_field("email").await?))
        }
    }
}

/// `self._get_mail_default_field_value_from_template(mail_template, mail_lang,
/// move, field)` (account_move_send.py:215): the value of a template field for
/// the move (may be Python `None`).
async fn template_field_value(
    recs: &Records,
    mail_template: &Value,
    mail_lang: &Value,
    move_ids: &Value,
    field: &str,
) -> OdooResult<Value> {
    let mut field_kwargs = Object::new();
    field_kwargs.insert("field".to_string(), Value::from(field));
    Ok(call_optional_value(
        recs
            .call("_get_mail_default_field_value_from_template", &[mail_template.clone(), mail_lang.clone(), move_ids.clone()], &field_kwargs)
            .await?,
    ))
}

// ---------------------------------------------------------------------------
// ATTACHMENTS (account_move_send.py:235-330).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_default_mail_attachments_widget(self, move, mail_template, invoice_edi_format=None, extra_edis=None, pdf_report=None)`
    /// (`@api.model`, account_move_send.py:240).
    pub async fn _get_default_mail_attachments_widget(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let mail_template_value: Value = p.get("mail_template", Value::Bool(false))?;
        let invoice_edi_format: Value = p.get("invoice_edi_format", Value::Null)?;
        let extra_edis: Value = p.get("extra_edis", Value::Null)?;
        let pdf_report: Value = p.get("pdf_report", Value::Null)?;
        p.done()?;
        let mut placeholder_kwargs = Object::new();
        placeholder_kwargs.insert("invoice_edi_format".to_string(), invoice_edi_format);
        placeholder_kwargs.insert("extra_edis".to_string(), extra_edis);
        placeholder_kwargs.insert("pdf_report".to_string(), pdf_report.clone());
        let mut dynamic_kwargs = Object::new();
        dynamic_kwargs.insert("pdf_report".to_string(), pdf_report);
        // self._get_placeholder_mail_attachments_data(move, ...) \
        //     + self._get_placeholder_mail_template_dynamic_attachments_data(move, mail_template, pdf_report=...) \
        //     + self._get_invoice_extra_attachments_data(move) \
        //     + self._get_mail_template_attachments_data(mail_template)
        let mut attachments = Vec::new();
        for call in [
            ("_get_placeholder_mail_attachments_data", vec![move_value.clone()], &placeholder_kwargs),
            (
                "_get_placeholder_mail_template_dynamic_attachments_data",
                vec![move_value.clone(), mail_template_value.clone()],
                &dynamic_kwargs,
            ),
            ("_get_invoice_extra_attachments_data", vec![move_value.clone()], &Object::new()),
            ("_get_mail_template_attachments_data", vec![mail_template_value.clone()], &Object::new()),
        ] {
            let (name, call_args, call_kwargs) = call;
            let part = call_value(recs.call(name, &call_args, call_kwargs).await?);
            attachments.extend(part.as_slice().unwrap_or_default().iter().cloned());
        }
        Ok(Ret::Value(Value::from_vec(attachments)))
    }
}

odoo_orm::method! {
    /// `_get_placeholder_mail_attachments_data(self, move, invoice_edi_format=None, extra_edis=None, pdf_report=None)`
    /// (`@api.model`, account_move_send.py:247): returns all the placeholder
    /// data. Should be extended to add placeholder based on the sending
    /// method. :param: move: The current move. :returns: A list of dictionary
    /// for each placeholder. * id: str: The (fake) id of the attachment, this
    /// is needed in rendering in t-key. * name: str: The name of the
    /// attachment. * mimetype: str: The mimetype of the attachment. *
    /// placeholder bool: Should be true to prevent download / deletion.
    pub async fn _get_placeholder_mail_attachments_data(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let _invoice_edi_format: Value = p.get("invoice_edi_format", Value::Null)?;
        let _extra_edis: Value = p.get("extra_edis", Value::Null)?;
        let pdf_report: Value = p.get("pdf_report", Value::Null)?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        // if move.invoice_pdf_report_id: return []
        if move_.get("invoice_pdf_report_id").await?.is_truthy() {
            return Ok(Ret::Value(v!([])));
        }
        // filename = move._get_invoice_report_filename(report=pdf_report)
        let mut filename_kwargs = Object::new();
        filename_kwargs.insert("report".to_string(), pdf_report);
        let filename = call_optional_value(
            move_.call("_get_invoice_report_filename", &[], &filename_kwargs).await?,
        );
        let filename_str = filename.to_string();
        let mut placeholder = Object::new();
        placeholder.insert("id".to_string(), Value::from(format!("placeholder_{filename_str}")));
        placeholder.insert("name".to_string(), filename);
        placeholder.insert("mimetype".to_string(), v!("application/pdf"));
        placeholder.insert("placeholder".to_string(), v!(true));
        Ok(Ret::Value(Value::from_vec(vec![Value::Object(placeholder)])))
    }
}

odoo_orm::method! {
    /// `_get_placeholder_mail_template_dynamic_attachments_data(self, move, mail_template, pdf_report=None)`
    /// (`@api.model`, account_move_send.py:268): this method returns the
    /// placeholder data for the dynamic attachments.
    pub async fn _get_placeholder_mail_template_dynamic_attachments_data(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let mail_template_value: Value = p.get("mail_template", Value::Bool(false))?;
        let pdf_report: Value = p.get("pdf_report", Value::Null)?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let move_ids = rec_ids_value(&move_)?;
        let mail_template = browse_arg(recs, "mail.template", &mail_template_value);
        // pdf_report = pdf_report or self._get_default_pdf_report_id(move)
        let pdf_report = if pdf_report.is_truthy() {
            pdf_report
        } else {
            call_ids_of(recs.call("_get_default_pdf_report_id", &[move_ids.clone()], &Object::new()).await?)
        };
        let report_model = recs.model("ir.actions.report");
        // invoice_template = pdf_report | self.env.ref('account.account_invoices')
        let account_invoices = recs
            .env()
            .ref_("account.account_invoices", true)
            .await?
            .ok_or_else(|| OdooError::internal("No record found for unique ID account.account_invoices."))?;
        let invoice_template = report_model.browse(ids_of_value(&pdf_report)).union_one(&account_invoices)?;
        // extra_mail_templates = mail_template.report_template_ids - invoice_template
        let extra_mail_templates = mail_template.recs("report_template_ids").await?.difference(&invoice_template)?;
        let mut attachments = Vec::new();
        for extra_mail_template in extra_mail_templates.iter() {
            let template_name = extra_mail_template.get("name").await?;
            let template_name_lower = match template_name.as_str() {
                Some(name) => name.to_lowercase(),
                // Python: `extra_mail_template.name.lower()` — AttributeError
                // on a falsy name
                None => {
                    return Err(OdooError::internal(
                        "'bool' object has no attribute 'lower' (the extra mail template has no name)",
                    ));
                }
            };
            let filename = if extra_mail_template.get("print_report_name").await?.is_truthy() {
                // move._get_invoice_mail_template_dynamic_report_filename(report=extra_mail_template)
                let mut filename_kwargs = Object::new();
                filename_kwargs.insert("report".to_string(), rec_ids_value(&extra_mail_template)?);
                call_optional_value(
                    move_.call("_get_invoice_mail_template_dynamic_report_filename", &[], &filename_kwargs).await?,
                )
                .to_string()
            } else {
                // f'{extra_mail_template.name.lower()}_{move.name}.pdf'
                format!(
                    "{}_{}.pdf",
                    template_name_lower,
                    move_.get("name").await?.to_string(),
                )
            };
            let mut attachment = Object::new();
            attachment.insert(
                "id".to_string(),
                Value::from(format!("placeholder_{template_name_lower}_{filename}")),
            );
            attachment.insert("name".to_string(), Value::from(filename));
            attachment.insert("mimetype".to_string(), v!("application/pdf"));
            attachment.insert("placeholder".to_string(), v!(true));
            attachment.insert(
                "dynamic_report".to_string(),
                extra_mail_template.get("report_name").await?,
            );
            attachments.push(Value::Object(attachment));
        }
        Ok(Ret::Value(Value::from_vec(attachments)))
    }
}

odoo_orm::method! {
    /// `_get_invoice_extra_attachments(self, move)` (`@api.model`,
    /// account_move_send.py:300).
    pub async fn _get_invoice_extra_attachments(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        // move.invoice_pdf_report_id
        Ok(Ret::Records(move_.recs("invoice_pdf_report_id").await?))
    }
}

odoo_orm::method! {
    /// `_get_invoice_extra_attachments_data(self, move)` (`@api.model`,
    /// account_move_send.py:304).
    pub async fn _get_invoice_extra_attachments_data(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let data = get_invoice_extra_attachments_data_impl(&move_).await?;
        Ok(Ret::Value(Value::from_vec(
            data.into_iter().map(Value::Object).collect::<Vec<Value>>(),
        )))
    }
}

/// The body of `_get_invoice_extra_attachments_data` (account_move_send.py:304),
/// on the typed shapes: one dict per attachment of the move.
pub(crate) async fn get_invoice_extra_attachments_data_impl(move_: &Records) -> OdooResult<Vec<Object>> {
    // self._get_invoice_extra_attachments(move) → move.invoice_pdf_report_id
    let attachments = move_.recs("invoice_pdf_report_id").await?;
    let mut data = Vec::new();
    for attachment in attachments.iter() {
        let mut entry = Object::new();
        entry.insert("id".to_string(), m2o_id_value(&attachment));
        entry.insert("name".to_string(), attachment.get("name").await?);
        entry.insert("mimetype".to_string(), attachment.get("mimetype").await?);
        entry.insert("placeholder".to_string(), v!(false));
        entry.insert("protect_from_deletion".to_string(), v!(true));
        data.push(entry);
    }
    Ok(data)
}

odoo_orm::method! {
    /// `_get_mail_template_attachments_data(self, mail_template)` (`@api.model`,
    /// account_move_send.py:317): returns all mail template data.
    pub async fn _get_mail_template_attachments_data(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_template_value: Value = p.get("mail_template", Value::Bool(false))?;
        p.done()?;
        let mail_template = browse_arg(recs, "mail.template", &mail_template_value);
        let template_id = match mail_template.ids().first() {
            Some(id) => id.to_value(),
            // Python: `mail_template.id` is `None` on an empty recordset
            None => Value::Null,
        };
        let mut data = Vec::new();
        for attachment in mail_template.recs("attachment_ids").await?.iter() {
            let mut entry = Object::new();
            entry.insert("id".to_string(), m2o_id_value(&attachment));
            entry.insert("name".to_string(), attachment.get("name").await?);
            entry.insert("mimetype".to_string(), attachment.get("mimetype").await?);
            entry.insert("placeholder".to_string(), v!(false));
            entry.insert("mail_template_id".to_string(), template_id.clone());
            entry.insert("protect_from_deletion".to_string(), v!(true));
            data.push(entry);
        }
        Ok(Ret::Value(Value::from_vec(data.into_iter().map(Value::Object).collect::<Vec<Value>>())))
    }
}

/// The ids of a dynamic-call result that carries a recordset (`False` when
/// empty — Python's falsy recordsets).
fn call_ids_of(ret: Ret) -> Value {
    match ret {
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
    }
}
