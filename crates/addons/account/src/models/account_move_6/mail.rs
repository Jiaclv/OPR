//! The reload-of-imported-data and mail helpers of
//! `odoo/addons/account/models/account_move.py` lines 7225-7295 (unit
//! account-mdl-account_move_6): `_reset_fields_for_reload`,
//! `action_reload_imported_data`, `_get_mail_template`,
//! `_notify_get_recipients_groups` and `_get_report_base_filename`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::util::call_value;

// ---------------------------------------------------------------------------
// _reset_fields_for_reload (account_move.py:7225-7239)
// ---------------------------------------------------------------------------

method! {
    /// `_reset_fields_for_reload(self)`: reset the imported-document fields,
    /// inside the `_get_edi_creation()` context (the dynamic lines only
    /// synchronize at the end). (account_move.py:7225)
    pub(crate) async fn _reset_fields_for_reload(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        todo!(
            "TODO(port): account_move.py:7226 uses account.move._get_edi_creation() \
             @contextmanager (unit account-mdl-account_move_4); the body inside the \
             with-block: move_form.partner_id = move_form.invoice_date = \
             move_form.invoice_payment_term_id = move_form.invoice_date_due = False; \
             move_form.ref = False when is_purchase_document(include_receipts=True); \
             move_form.name = False when is_sale_document(include_receipts=True) and \
             quick_edit_mode; move_form.payment_reference = False; \
             move_form.currency_id = move_form.company_currency_id; \
             move_form.invoice_line_ids = [Command.clear()]"
        );
    }
}

// ---------------------------------------------------------------------------
// action_reload_imported_data (account_move.py:7241-7255)
// ---------------------------------------------------------------------------

method! {
    /// `action_reload_imported_data(self)`: reset the move and re-import the
    /// files of the import source attachment. (account_move.py:7241)
    pub(crate) async fn action_reload_imported_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let recs = recs.with_context(vals! {"skip_is_manually_modified": true});

        // try:
        //     self._reset_fields_for_reload()
        //     files_data = self._to_files_data(self.import_source_attachment_id)
        //     files_data.extend(self._unwrap_attachments(files_data))
        //     file_data_groups = self._group_files_data_into_groups_of_mixed_types(files_data)
        //     self._extend_with_attachments(file_data_groups[0])
        // except Exception as e:
        //     _logger.warning("Error while reloading imported data on account.move %d: %s", self.id, e)
        //     raise UserError(_("Couldn't reload data."))
        let result: OdooResult<()> = async {
            call_value(&recs, "_reset_fields_for_reload", &[], &Object::new()).await?;
            let import_source = recs.get("import_source_attachment_id").await?;
            let mut files_data =
                call_value(&recs, "_to_files_data", &[import_source], &Object::new()).await?;
            // files_data.extend(self._unwrap_attachments(files_data))
            let unwrapped = call_value(&recs, "_unwrap_attachments", &[files_data.clone()], &Object::new()).await?;
            if let Some(items) = unwrapped.as_slice() {
                for item in items {
                    files_data.push(item.clone());
                }
            }
            let file_data_groups = call_value(
                &recs,
                "_group_files_data_into_groups_of_mixed_types",
                &[files_data],
                &Object::new(),
            )
            .await?;
            let first_group = file_data_groups.idx(0).cloned().unwrap_or(Value::Bool(false));
            call_value(&recs, "_extend_with_attachments", &[first_group], &Object::new()).await?;
            Ok(())
        }
        .await;
        if let Err(error) = result {
            // _logger.warning("Error while reloading imported data on account.move %d: %s", self.id, e)
            odoo::logging::Logger::new("odoo.addons.account.models.account_move")
                .warning(format!(
                    "Error while reloading imported data on account.move {}: {}",
                    recs.id()?.to_value(),
                    error,
                ));
            return Err(OdooError::user("Couldn't reload data."));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// _get_mail_template (account_move.py:7257-7268)
// ---------------------------------------------------------------------------

method! {
    /// `_get_mail_template(self)`: the correct mail template based on the
    /// current move type. (account_move.py:7257)
    pub(crate) async fn _get_mail_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut template_xmlid = "account.email_template_edi_invoice";
        if all_of_move_type(recs, "out_refund").await? {
            template_xmlid = "account.email_template_edi_credit_note";
        } else if all_of_move_type_with_self_billing(recs, "in_invoice").await? {
            template_xmlid = "account.email_template_edi_self_billing_invoice";
        } else if all_of_move_type_with_self_billing(recs, "in_refund").await? {
            template_xmlid = "account.email_template_edi_self_billing_credit_note";
        }
        let template = recs.env().ref_(template_xmlid, true).await?;
        match template {
            Some(template) => Ok(template.into()),
            None => Err(OdooError::internal(format!(
                "No record found for unique ID '{template_xmlid}'. It may have been deleted."
            ))),
        }
    }
}

/// `all(move.move_type == move_type for move in self)`.
async fn all_of_move_type(recs: &Records, move_type: &str) -> OdooResult<bool> {
    for move_ in recs.iter() {
        if move_.get("move_type").await?.as_str() != Some(move_type) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `all(move.move_type == move_type and move.journal_id.is_self_billing
/// for move in self)`.
async fn all_of_move_type_with_self_billing(recs: &Records, move_type: &str) -> OdooResult<bool> {
    for move_ in recs.iter() {
        if move_.get("move_type").await?.as_str() != Some(move_type)
            || !move_.recs("journal_id").await?.get("is_self_billing").await?.is_truthy()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// _notify_get_recipients_groups (account_move.py:7270-7292)
// ---------------------------------------------------------------------------

method! {
    /// `_notify_get_recipients_groups(self, message, model_description)`: add
    /// a recipient group for the partners that have been manually added as
    /// recipients, so that they can access the invoice.
    /// (account_move.py:7270)
    pub(crate) async fn _notify_get_recipients_groups(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Bool(false))?;
        let model_description: Value = p.get("model_description", Value::Bool(false))?;
        let _ = model_description;
        p.done()?;
        // groups = super()._notify_get_recipients_groups(message, model_description)
        let groups = cx.call_super(recs, args, kwargs).await?;
        recs.ensure_one()?;

        if recs.get("move_type").await?.as_str() != Some("entry") {
            // message.partner_ids — the `message` argument travels as its id
            // (the RPC shape of a recordset)
            let message = recs.model("mail.message").browse(
                message_value.as_i64().map(Id::Db).map(|id| vec![id]).unwrap_or_default(),
            );
            // partner_ids = (message.partner_ids | message.partner_cc_ids).ids
            let partner_ids = message
                .recs("partner_ids")
                .await?
                .union_one(&message.recs("partner_cc_ids").await?)?
                .ids()
                .iter()
                .map(|id| Value::Int(id.as_i64().unwrap_or(0)))
                .collect::<Vec<_>>();
            call_value(recs, "_portal_ensure_token", &[], &Object::new()).await?;
            // access_link = self._notify_get_action_link('view', access_token=self.access_token)
            let access_token = recs.get("access_token").await?;
            let access_link = call_value(
                recs,
                "_notify_get_action_link",
                &[v!("view")],
                &vals! {"access_token": access_token},
            )
            .await?;
            // button_access = {'url': access_link} if access_link else {}
            let button_access = if access_link.is_truthy() {
                v!({"url": access_link})
            } else {
                v!({})
            };
            let _ = (&partner_ids, &button_access);
            // recipient_group = (
            //     'additional_intended_recipient',
            //     lambda pdata: pdata['id'] in partner_ids
            //         and pdata['id'] != self.partner_id.id and pdata['type'] != 'user',
            //     {'has_button_access': True, 'button_access': button_access},
            // )
            // groups.insert(0, recipient_group)
            todo!(
                "TODO(port): account_move.py:7282 the recipient group carries a Python \
                 callable predicate (lambda pdata: ...) which cannot travel through Ret \
                 (contract §13); needs a predicate convention in mail.thread._notify \
                 (unit mail-models) to insert the group at the front of `groups`"
            );
        }
        Ok(groups)
    }
}

// ---------------------------------------------------------------------------
// _get_report_base_filename (account_move.py:7294-7295)
// ---------------------------------------------------------------------------

method! {
    /// `_get_report_base_filename(self)` (account_move.py:7294).
    pub(crate) async fn _get_report_base_filename(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // return self._get_move_display_name()
        let name = call_value(recs, "_get_move_display_name", &[], &Object::new()).await?;
        Ok(name.into())
    }
}
