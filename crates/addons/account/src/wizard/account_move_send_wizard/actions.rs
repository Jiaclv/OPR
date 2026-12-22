//! The "BUSINESS METHODS" and "BUSINESS ACTIONS" sections of
//! `odoo/addons/account/wizard/account_move_send_wizard.py` (lines 351-410).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::mail::html_remove_xpath;

use super::{call_recs, call_value, ids_list_value_of, m2o_id_value, or_empty_seq, py_or, rec_ids_value, ret_object};

// ---------------------------------------------------------------------------
// BUSINESS METHODS
// ---------------------------------------------------------------------------

method! {
    /// `_get_sending_settings(self)` (account_move_send_wizard.py:355).
    pub async fn _get_sending_settings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let mut send_settings = Object::new();
        send_settings.insert("sending_methods".to_string(), or_empty_seq(&recs.get("sending_methods").await?));
        send_settings.insert("invoice_edi_format".to_string(), recs.get("invoice_edi_format").await?);
        send_settings.insert("extra_edis".to_string(), or_empty_seq(&recs.get("extra_edis").await?));
        // Python carries the recordset; the dynamic call takes its ids
        send_settings.insert("pdf_report".to_string(), rec_ids_value(&recs.recs("pdf_report_id").await?)?);
        send_settings.insert("author_user_id".to_string(), recs.env().user().id()?.to_value());
        send_settings.insert(
            "author_partner_id".to_string(),
            recs.env().user().recs("partner_id").await?.id()?.to_value(),
        );
        // `if self.sending_methods and 'email' in self.sending_methods:`
        let sending_methods = recs.get("sending_methods").await?;
        if sending_methods.is_truthy()
            && sending_methods.as_slice().unwrap_or(&[]).iter().any(|method| method.as_str() == Some("email"))
        {
            send_settings.insert("mail_template".to_string(), rec_ids_value(&recs.recs("template_id").await?)?);
            send_settings.insert("mail_lang".to_string(), recs.get("lang").await?);
            send_settings.insert("mail_body".to_string(), recs.get("body").await?);
            send_settings.insert("mail_subject".to_string(), recs.get("subject").await?);
            send_settings.insert(
                "mail_partner_ids".to_string(),
                Value::from_vec(ids_list_value_of(&recs.recs("mail_partner_ids").await?)),
            );
        }
        // `if self.display_attachments_widget:`
        if recs.get("display_attachments_widget").await?.is_truthy() {
            send_settings.insert("mail_attachments_widget".to_string(), recs.get("mail_attachments_widget").await?);
        }
        Ok(Ret::Value(Value::Object(send_settings)))
    }
}

method! {
    /// `_update_preferred_settings(self)` (account_move_send_wizard.py:377):
    /// if the partner's settings are not set, we use them as partner's default.
    pub async fn _update_preferred_settings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let mv = recs.recs("move_id").await?;
        let partner = mv.recs("partner_id").await?;
        let has_no_report_template = partner.recs("invoice_template_pdf_report_id").await?.is_empty();
        let default_report = call_recs(
            recs.call("_get_default_pdf_report_id", &[rec_ids_value(&mv)?], &Object::new()).await?,
            &recs.model("ir.actions.report"),
        );
        let pdf_report = recs.recs("pdf_report_id").await?;
        // `self.pdf_report_id != self._get_default_pdf_report_id(self.move_id)`
        // — recordset equality
        if has_no_report_template && pdf_report != default_report {
            partner.sudo(true).set("invoice_template_pdf_report_id", m2o_id_value(&pdf_report)).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// BUSINESS ACTIONS
// ---------------------------------------------------------------------------

method! {
    /// `open_template_creation_wizard(self)` (account_move_send_wizard.py:280):
    /// hit save as template button: opens a wizard that prompts for the
    /// template's subject. `create_mail_template` is called when saving the
    /// new wizard.
    pub async fn open_template_creation_wizard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let view = recs
            .env()
            .ref_("mail.mail_compose_message_view_form_template_save", true)
            .await?
            .ok_or_else(|| OdooError::internal("'mail.mail_compose_message_view_form_template_save' was not found"))?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "view_mode": "form",
            "view_id": view.id()?.to_value(),
            "name": "Create a Mail Template",
            "res_model": recs.model_name(),
            "context": v!({"dialog_size": "medium"}),
            "target": "new",
            "res_id": recs.id()?.to_value(),
        })))
    }
}

method! {
    /// `create_mail_template(self)` (account_move_send_wizard.py:297): creates
    /// a mail template with the current mail composer's fields.
    pub async fn create_mail_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `if not self.model or not self.model in self.env:`
        let model = recs.get("model").await?;
        if !model.is_truthy() || !recs.env().contains_model(model.as_str().unwrap_or_default()) {
            return Err(OdooError::user("Template creation from composer requires a valid model."));
        }
        let model_name = model.as_str().unwrap_or_default();
        let model_id = call_value(recs.model("ir.model").call("_get_id", &[Value::from(model_name)], &Object::new()).await?);
        let body = recs.get("body").await?;
        let mut template_body = body.clone();
        if template_body.is_truthy() {
            // `html_remove_xpath(template_body, "//*[hasclass('o_mail_reply_container')]")`
            let body_text = template_body.as_str().ok_or_else(|| OdooError::internal("expected a string body"))?;
            template_body = Value::from(html_remove_xpath(body_text, "//*[hasclass('o_mail_reply_container')]"));
        }
        let values = vals! {
            "name": py_or(&recs.get("template_name").await?, &recs.get("subject").await?),
            "subject": recs.get("subject").await?,
            "body_html": template_body,
            "model_id": model_id,
            "use_default_to": true,
            "user_id": recs.env().uid(),
        };
        let template = call_recs(
            recs.model("mail.template").call("create", &[Value::Object(values)], &Object::new()).await?,
            &recs.model("mail.template"),
        );

        // save the new cleaned template, keep the original body
        let write_vals = vals! {"template_id": m2o_id_value(&template), "body": body};
        recs.call("write", &[Value::Object(write_vals)], &Object::new()).await?;

        // `return _reopen(self, self.id, self.model,
        //  context={**self.env.context, 'dialog_size': 'large'})`
        todo!("TODO(port): account_move_send_wizard.py:318 uses mail_compose_message._reopen (unit mail-wiz-mail_compose_message)")
    }
}

method! {
    /// `cancel_save_template(self)` (account_move_send_wizard.py:321): restore
    /// old subject when canceling the 'save as template' action as it was
    /// erased to let user give a more custom input.
    pub async fn cancel_save_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `return _reopen(self, self.id, self.model,
        //  context={**self.env.context, 'dialog_size': 'large'})`
        todo!("TODO(port): account_move_send_wizard.py:325 uses mail_compose_message._reopen (unit mail-wiz-mail_compose_message)")
    }
}

method! {
    /// `_action_download(self, attachments)` (account_move_send_wizard.py:388),
    /// `@api.model`: download the PDF attachment, or a zip of attachments if
    /// there are more than one. (The registered form takes the attachment
    /// ids — a recordset cannot travel through a dynamic call.)
    pub async fn _action_download(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachments = p.opt::<Value>("attachments")?
            .ok_or_else(|| OdooError::internal("_action_download() missing 1 required positional argument: 'attachments'"))?;
        p.done()?;
        // `f'/account/download_invoice_attachments/{",".join(map(str, attachments.ids))}'`
        let joined = attachments
            .to_ids()
            .unwrap_or_default()
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_url",
            "url": format!("/account/download_invoice_attachments/{joined}"),
            "close": true,
        })))
    }
}

method! {
    /// `action_send_and_print(self, allow_fallback_pdf=False)` (account_move_send_wizard.py:396):
    /// create invoice documents and send them.
    pub async fn action_send_and_print(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allow_fallback_pdf: bool = p.get("allow_fallback_pdf", false)?;
        p.done()?;
        recs.ensure_one()?;
        // `if self.alerts: self._raise_danger_alerts(self.alerts)`
        let alerts = recs.get("alerts").await?;
        if alerts.is_truthy() {
            recs.call("_raise_danger_alerts", &[alerts.clone()], &Object::new()).await?;
        }
        recs.call("_update_preferred_settings", &[], &Object::new()).await?;

        // `self._generate_and_send_invoices(self.move_id,
        //  **self._get_sending_settings(), allow_fallback_pdf=allow_fallback_pdf)`
        let mut send_kwargs = ret_object(recs.call("_get_sending_settings", &[], &Object::new()).await?, "_get_sending_settings")?;
        send_kwargs.insert("allow_fallback_pdf".to_string(), Value::from(allow_fallback_pdf));
        let move_ids = rec_ids_value(&recs.recs("move_id").await?)?;
        let attachments = call_recs(
            recs.call("_generate_and_send_invoices", &[move_ids], &send_kwargs).await?,
            &recs.model("ir.attachment"),
        );

        // `if attachments and self.sending_methods and 'manual' in self.sending_methods:`
        let sending_methods = recs.get("sending_methods").await?;
        if !attachments.is_empty()
            && sending_methods.is_truthy()
            && sending_methods.as_slice().unwrap_or(&[]).iter().any(|method| method.as_str() == Some("manual"))
        {
            recs.call("_action_download", &[rec_ids_value(&attachments)?], &Object::new()).await
        } else {
            Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
        }
    }
}
