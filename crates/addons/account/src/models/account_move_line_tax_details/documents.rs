//! Port of `odoo/addons/account/models/account_move_send.py`, the document
//! generation and sending sections (lines 409-815) (unit
//! account-mdl-account_move_line_tax_details).
//!
//! The `moves_data` / `invoices_data` dicts are [`MovesData`] values; the
//! registered (dynamic) forms of the mutating methods return the updated dict
//! — Python returns `None` and mutates the caller's dicts in place, which a
//! `Value` boundary cannot carry (see the status file, Deviations).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::shared::{
    browse_arg, call_optional_value, call_value, ids_of_value, ids_value_list, m2o_id_value,
    push_group, rec_ids_value, IntGroups, LOGGER_NAME, MovesData,
};

use super::helpers::{format_error_html, format_error_text};

/// `x.get('key') is truthy` on a dict value.
pub(crate) fn get_truthy(data: &Object, key: &str) -> bool {
    data.get(key).is_some_and(|value| value.is_truthy())
}

/// `x.get('key') is truthy` on a dict *value* (a falsy non-dict is falsy,
/// like Python's `{}.get` on anything but a dict raising).
fn value_get_truthy(value: &Value, key: &str) -> bool {
    value.as_object().is_some_and(|data| get_truthy(data, key))
}

/// The integer id of a single record (Python `rec.id`); a not-yet-saved record
/// is an error.
fn int_id_of(recs: &Records, what: &str) -> OdooResult<i64> {
    recs.ids()
        .first()
        .and_then(|id| id.as_i64())
        .ok_or_else(|| OdooError::internal(format!("{what} has no database id")))
}

/// The entry of a `_get_splitted_report` result for an invoice id (Python
/// `content_by_id[invoice.id]`; the "unidentified" bucket travels under the
/// `"False"` key — see the status file).
fn splitted_get<'a>(content_by_id: &'a Value, id: Option<i64>) -> OdooResult<&'a Value> {
    let key = match id {
        Some(id) => id.to_string(),
        None => "False".to_string(),
    };
    content_by_id.get(&key).ok_or_else(|| OdooError::internal(format!("KeyError: {key} in the splitted report")))
}

// ---------------------------------------------------------------------------
// HOOKS (account_move_send.py:409-472).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_hook_invoice_document_before_pdf_report_render(self, invoice, invoice_data)`
    /// (`@api.model`, account_move_send.py:410): hook allowing to add some
    /// extra data for the invoice passed as parameter before the rendering of
    /// the pdf report. TO OVERRIDE.
    pub async fn _hook_invoice_document_before_pdf_report_render(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_prepare_invoice_pdf_report(self, invoices_data)` (`@api.model`,
    /// account_move_send.py:418): prepare the pdf report for the invoices.
    ///
    /// The registered form takes the `(move_ids, vals)` pairs of
    /// [`MovesData`] and returns the updated dict.
    pub async fn _prepare_invoice_pdf_report(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let invoices_data_value: Value = p.get("invoices_data", Value::Bool(false))?;
        p.done()?;
        let mut invoices_data = MovesData::from_value(&invoices_data_value, &recs.model("account.move"))?;
        prepare_invoice_pdf_report_impl(recs, &mut invoices_data).await?;
        Ok(Ret::Value(invoices_data.to_value()?))
    }
}

/// The body of `_prepare_invoice_pdf_report` (account_move_send.py:418), on
/// the typed shapes: one `pdf_attachment_values` per invoice.
pub(crate) async fn prepare_invoice_pdf_report_impl(
    recs: &Records,
    invoices_data: &mut MovesData,
) -> OdooResult<()> {
    // grouped_invoices_by_report = defaultdict(dict)
    // for invoice, invoice_data in invoices_data.items():
    //     grouped_invoices_by_report[invoice_data['pdf_report'], invoice.company_id][invoice] = invoice_data
    let mut grouped: Vec<((Value, Value), Vec<usize>)> = Vec::new();
    for (index, (invoice, invoice_data)) in invoices_data.iter().enumerate() {
        let pdf_report = invoice_data
            .get("pdf_report")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'pdf_report' in the invoice data"))?;
        let company = invoice.recs("company_id").await?;
        let company_ids = rec_ids_value(&company)?;
        let key = (pdf_report, company_ids);
        match grouped.iter_mut().find(|(group_key, _)| group_key.0.py_eq(&key.0) && group_key.1.py_eq(&key.1)) {
            Some((_, entries)) => entries.push(index),
            None => grouped.push((key, vec![index])),
        }
    }
    for ((pdf_report_ids, _company_ids), entries) in &grouped {
        let pdf_report = recs.model("ir.actions.report").browse(ids_of_value(pdf_report_ids));
        pdf_report.ensure_one()?;
        let report_name = pdf_report.get("report_name").await?;
        // ids = [inv.id for inv in group_invoices_data]
        let mut ids: Vec<i64> = Vec::with_capacity(entries.len());
        for &index in entries {
            let (invoice, _) = invoices_data.entry(index);
            ids.push(int_id_of(invoice, "the invoice")?);
        }
        // content, report_type = self.env['ir.actions.report']._pre_render_qweb_pdf(
        //         pdf_report.report_name, res_ids=ids)
        let mut render_kwargs = Object::new();
        render_kwargs.insert(
            "res_ids".to_string(),
            Value::from_vec(ids.iter().map(|id| Value::Int(*id)).collect::<Vec<Value>>()),
        );
        let rendered = call_value(
            recs
                .model("ir.actions.report")
                .call("_pre_render_qweb_pdf", &[report_name.clone()], &render_kwargs)
                .await?,
        );
        let rendered_parts = rendered
            .as_slice()
            .filter(|parts| parts.len() == 2)
            .ok_or_else(|| OdooError::internal("ir.actions.report._pre_render_qweb_pdf did not return a pair"))?;
        let content = rendered_parts[0].clone();
        let report_type = rendered_parts[1].clone();
        // content_by_id = self.env['ir.actions.report']._get_splitted_report(
        //         pdf_report.report_name, content, report_type)
        let content_by_id = call_value(
            recs
                .model("ir.actions.report")
                .call("_get_splitted_report", &[report_name, content, report_type], &Object::new())
                .await?,
        );
        // if len(content_by_id) == 1 and False in content_by_id:
        if content_by_id.len() == Some(1) && content_by_id.get("False").is_some() {
            let ids_repr = format!(
                "[{}]",
                ids.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(", ")
            );
            return Err(OdooError::validation(format!(
                "Cannot identify the invoices in the generated PDF: {ids_repr}"
            )));
        }
        for &index in entries {
            let (invoice, invoice_data) = invoices_data.entry_mut(index);
            let invoice_id = int_id_of(invoice, "the invoice")?;
            // 'raw': content_by_id[invoice.id] — Python raises KeyError when
            // the split lost the invoice
            let raw = splitted_get(&content_by_id, Some(invoice_id))?.clone();
            // 'name': invoice._get_invoice_report_filename(report=pdf_report)
            let mut filename_kwargs = Object::new();
            filename_kwargs.insert("report".to_string(), pdf_report_ids.clone());
            let filename = call_optional_value(invoice.call("_get_invoice_report_filename", &[], &filename_kwargs).await?);
            let mut attachment_values = Object::new();
            attachment_values.insert("name".to_string(), filename);
            attachment_values.insert("raw".to_string(), raw);
            attachment_values.insert("mimetype".to_string(), v!("application/pdf"));
            attachment_values.insert("res_model".to_string(), v!("account.move")); // invoice._name
            attachment_values.insert("res_id".to_string(), Value::Int(invoice_id));
            // 'res_field': 'invoice_pdf_report_file', # Binary field
            attachment_values.insert("res_field".to_string(), v!("invoice_pdf_report_file"));
            invoice_data.insert("pdf_attachment_values".to_string(), Value::Object(attachment_values));
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_prepare_invoice_proforma_pdf_report(self, invoice, invoice_data)`
    /// (`@api.model`, account_move_send.py:447): prepare the proforma pdf
    /// report for the invoice passed as parameter.
    ///
    /// The registered form takes the invoice data dict and returns the
    /// updated one.
    pub async fn _prepare_invoice_proforma_pdf_report(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("invoice", Value::Bool(false))?;
        let invoice_data_value: Value = p.get("invoice_data", Value::Bool(false))?;
        p.done()?;
        let invoice = browse_arg(recs, "account.move", &move_value);
        invoice.ensure_one()?;
        let mut invoice_data = Object::from_value(&invoice_data_value)?;
        prepare_invoice_proforma_pdf_report_impl(recs, &invoice, &mut invoice_data).await?;
        Ok(Ret::Value(Value::Object(invoice_data)))
    }
}

/// The body of `_prepare_invoice_proforma_pdf_report` (account_move_send.py:447),
/// on the typed shapes.
pub(crate) async fn prepare_invoice_proforma_pdf_report_impl(
    recs: &Records,
    invoice: &Records,
    invoice_data: &mut Object,
) -> OdooResult<()> {
    // pdf_report = invoice_data['pdf_report']
    let pdf_report_ids = invoice_data
        .get("pdf_report")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'pdf_report' in the invoice data"))?;
    let pdf_report = recs.model("ir.actions.report").browse(ids_of_value(&pdf_report_ids));
    pdf_report.ensure_one()?;
    let report_name = pdf_report.get("report_name").await?;
    // content, report_type = self.env['ir.actions.report']._pre_render_qweb_pdf(
    //         pdf_report.report_name, invoice.ids, data={'proforma': True})
    let mut render_kwargs = Object::new();
    render_kwargs.insert("data".to_string(), vals!({"proforma": true}).into());
    let rendered = call_value(
        recs
            .model("ir.actions.report")
            .call("_pre_render_qweb_pdf", &[report_name.clone(), ids_value_list(invoice)], &render_kwargs)
            .await?,
    );
    let rendered_parts = rendered
        .as_slice()
        .filter(|parts| parts.len() == 2)
        .ok_or_else(|| OdooError::internal("ir.actions.report._pre_render_qweb_pdf did not return a pair"))?;
    let content = rendered_parts[0].clone();
    let report_type = rendered_parts[1].clone();
    // content_by_id = self.env['ir.actions.report']._get_splitted_report(
    //         pdf_report.report_name, content, report_type)
    let content_by_id = call_value(
        recs
            .model("ir.actions.report")
            .call("_get_splitted_report", &[report_name, content, report_type], &Object::new())
            .await?,
    );
    let invoice_id = int_id_of(invoice, "the invoice")?;
    let raw = splitted_get(&content_by_id, Some(invoice_id))?.clone();
    // 'name': invoice._get_invoice_proforma_pdf_report_filename()
    let filename = call_optional_value(
        invoice.call("_get_invoice_proforma_pdf_report_filename", &[], &Object::new()).await?,
    );
    let mut attachment_values = Object::new();
    attachment_values.insert("raw".to_string(), raw);
    attachment_values.insert("name".to_string(), filename);
    attachment_values.insert("mimetype".to_string(), v!("application/pdf"));
    attachment_values.insert("res_model".to_string(), v!("account.move")); // invoice._name
    attachment_values.insert("res_id".to_string(), Value::Int(invoice_id));
    invoice_data.insert("proforma_pdf_attachment_values".to_string(), Value::Object(attachment_values));
    Ok(())
}

odoo_orm::method! {
    /// `_hook_invoice_document_after_pdf_report_render(self, invoice, invoice_data)`
    /// (`@api.model`, account_move_send.py:465): hook allowing to add some
    /// extra data for the invoice passed as parameter after the rendering of
    /// the (proforma) pdf report. TO OVERRIDE.
    pub async fn _hook_invoice_document_after_pdf_report_render(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_link_invoice_documents` (account_move_send.py:474-493).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_link_invoice_documents(self, invoices_data)` (`@api.model`,
    /// account_move_send.py:475): create the attachments containing the
    /// pdf/electronic documents for the invoices passed as parameter.
    pub async fn _link_invoice_documents(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let invoices_data_value: Value = p.get("invoices_data", Value::Bool(false))?;
        p.done()?;
        let mut invoices_data = MovesData::from_value(&invoices_data_value, &recs.model("account.move"))?;
        link_invoice_documents_impl(recs, &mut invoices_data).await?;
        Ok(Ret::None)
    }
}

/// The body of `_link_invoice_documents` (account_move_send.py:475), on the
/// typed shapes.
pub(crate) async fn link_invoice_documents_impl(
    recs: &Records,
    invoices_data: &mut MovesData,
) -> OdooResult<()> {
    // create an attachment that will become 'invoice_pdf_report_file'
    // note: Binary is used for security reason
    // attachment_to_create = [invoice_data['pdf_attachment_values'] ...]
    let mut attachment_to_create: Vec<Object> = Vec::new();
    for (_invoice, invoice_data) in invoices_data.iter() {
        if get_truthy(invoice_data, "pdf_attachment_values") {
            let values = invoice_data
                .get("pdf_attachment_values")
                .and_then(Value::as_object)
                .ok_or_else(|| OdooError::internal("'pdf_attachment_values' of the invoice data is not a dict"))?;
            attachment_to_create.push(values.clone());
        }
    }
    if attachment_to_create.is_empty() {
        return Ok(());
    }
    // attachments = self.sudo().env['ir.attachment'].create(attachment_to_create)
    let attachments = recs.sudo(true).model("ir.attachment").create(attachment_to_create).await?;
    // res_id_to_attachment = {attachment.res_id: attachment for attachment in attachments}
    let mut res_id_to_attachment: Vec<(i64, Records)> = Vec::new();
    for attachment in attachments.iter() {
        let res_id = attachment
            .get("res_id")
            .await?
            .as_i64()
            .ok_or_else(|| OdooError::internal("the created attachment has no res_id"))?;
        res_id_to_attachment.push((res_id, attachment));
    }
    for (invoice, _invoice_data) in invoices_data.entries_mut() {
        let invoice_id = int_id_of(invoice, "the invoice")?;
        // if attachment := res_id_to_attachment.get(invoice.id):
        let attachment = res_id_to_attachment.iter().find(|(res_id, _)| *res_id == invoice_id).map(|(_, record)| record);
        if let Some(attachment) = attachment {
            // invoice.message_main_attachment_id = attachment
            invoice.set("message_main_attachment_id", m2o_id_value(attachment)).await?;
            // invoice.invalidate_recordset(fnames=['invoice_pdf_report_id', 'invoice_pdf_report_file'])
            invoice
                .invalidate_recordset(Some(&["invoice_pdf_report_id", "invoice_pdf_report_file"]), true)
                .await?;
            invoice.set("is_move_sent", true).await?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `_hook_if_errors` / `_hook_if_success` (account_move_send.py:495-538).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_hook_if_errors(self, moves_data, allow_raising=True)` (`@api.model`,
    /// account_move_send.py:496): process errors found so far when generating
    /// the documents.
    pub async fn _hook_if_errors(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_data_value: Value = p.get("moves_data", Value::Bool(false))?;
        let allow_raising: bool = p.get("allow_raising", true)?;
        p.done()?;
        let moves_data = MovesData::from_value(&moves_data_value, &recs.model("account.move"))?;
        hook_if_errors_impl(recs, &moves_data, allow_raising).await?;
        Ok(Ret::None)
    }
}

/// The body of `_hook_if_errors` (account_move_send.py:496), on the typed
/// shapes.
pub(crate) async fn hook_if_errors_impl(
    recs: &Records,
    moves_data: &MovesData,
    allow_raising: bool,
) -> OdooResult<()> {
    let mut group_by_partner: IntGroups = Vec::new();
    for (move_, move_data) in moves_data.iter() {
        let error = move_data
            .get("error")
            .ok_or_else(|| OdooError::internal("KeyError: 'error' in the move data"))?;
        if allow_raising {
            return Err(OdooError::user(format_error_text(error)?));
        }
        // group_by_partner[move_data['author_partner_id']].append(move.id)
        let author_partner_id = move_data
            .get("author_partner_id")
            .and_then(Value::as_i64)
            .ok_or_else(|| OdooError::internal("KeyError: 'author_partner_id' in the move data"))?;
        push_group(
            &mut group_by_partner,
            author_partner_id,
            Value::Int(int_id_of(move_, "the move")?),
        );
        // move.message_post(body=self._format_error_html(error))
        let mut message_kwargs = Object::new();
        message_kwargs.insert("body".to_string(), Value::from(format_error_html(error)?));
        move_.call("message_post", &[], &message_kwargs).await?;
    }
    // self._send_notifications_to_partners(group_by_partner, is_success=False)
    send_notifications_to_partners_impl(recs, &group_by_partner, false).await
}

odoo_orm::method! {
    /// `_hook_if_success(self, moves_data, from_cron=False)` (`@api.model`,
    /// account_move_send.py:507): process (typically send) successful
    /// documents.
    pub async fn _hook_if_success(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_data_value: Value = p.get("moves_data", Value::Bool(false))?;
        let from_cron: bool = p.get("from_cron", false)?;
        p.done()?;
        let moves_data = MovesData::from_value(&moves_data_value, &recs.model("account.move"))?;
        hook_if_success_impl(recs, &moves_data, from_cron).await?;
        Ok(Ret::None)
    }
}

/// The body of `_hook_if_success` (account_move_send.py:507), on the typed
/// shapes.
pub(crate) async fn hook_if_success_impl(
    recs: &Records,
    moves_data: &MovesData,
    from_cron: bool,
) -> OdooResult<()> {
    let mut group_by_partner: IntGroups = Vec::new();
    let mut to_send_mail = MovesData::new();
    for (move_, move_data) in moves_data.iter() {
        if from_cron {
            // group_by_partner[move_data['author_partner_id']].append(move.id)
            let author_partner_id = move_data
                .get("author_partner_id")
                .and_then(Value::as_i64)
                .ok_or_else(|| OdooError::internal("KeyError: 'author_partner_id' in the move data"))?;
            push_group(&mut group_by_partner, author_partner_id, Value::Int(int_id_of(move_, "the move")?));
        }
        let sending_methods = move_data
            .get("sending_methods")
            .ok_or_else(|| OdooError::internal("KeyError: 'sending_methods' in the move data"))?;
        // if 'email' in move_data['sending_methods']
        //         and self._is_applicable_to_move('email', move, **move_data):
        if super::shared::value_list_contains(sending_methods, &v!("email")) {
            let applicability_kwargs = move_data.clone(); // **move_data
            let applicable = call_value(
                recs
                    .call(
                        "_is_applicable_to_move",
                        &[v!("email"), rec_ids_value(move_)?],
                        &applicability_kwargs,
                    )
                    .await?,
            );
            if applicable.is_truthy() {
                to_send_mail.insert(move_.clone(), move_data.clone());
            }
        }
    }
    // self._send_mails(to_send_mail)
    send_mails_impl(recs, &mut to_send_mail).await?;
    // self._send_notifications_to_partners(group_by_partner)
    send_notifications_to_partners_impl(recs, &group_by_partner, true).await?;
    // Notify subscribers.
    for (move_, move_data) in moves_data.iter() {
        // if not move.is_invoice(include_receipts=True): continue
        let is_invoice = call_value(move_.call("is_invoice", &[v!(true)], &Object::new()).await?);
        if !is_invoice.is_truthy() {
            continue;
        }
        let notified = async {
            let move_ids = rec_ids_value(move_)?;
            // move.journal_id.with_context(
            //         einvoice_notification_author_id=move_data.get('author_partner_id'))
            let journal = move_.recs("journal_id").await?;
            let mut notify_context = Object::new();
            notify_context.insert(
                "einvoice_notification_author_id".to_string(),
                move_data.get("author_partner_id").cloned().unwrap_or(Value::Null),
            );
            // mail_params={'attachment_ids': [Command.create({
            //         'name': attachment.name, 'raw': attachment.raw,
            //         'mimetype': attachment.mimetype})
            //         for attachment in self._get_invoice_extra_attachments(move)]}
            let extra_attachments = super::shared::call_recs(
                recs.call("_get_invoice_extra_attachments", &[move_ids.clone()], &Object::new()).await?,
                &recs.model("ir.attachment"),
            );
            let mut attachment_commands: Vec<Value> = Vec::new();
            for attachment in extra_attachments.iter() {
                let mut attachment_vals = Object::new();
                attachment_vals.insert("name".to_string(), attachment.get("name").await?);
                attachment_vals.insert("raw".to_string(), attachment.get("raw").await?);
                attachment_vals.insert("mimetype".to_string(), attachment.get("mimetype").await?);
                // Command.create({...}) → (0, 0, vals)
                attachment_commands.push(Value::Tuple(vec![v!(0), v!(0), Value::Object(attachment_vals)]));
            }
            let mut mail_params = Object::new();
            mail_params.insert("attachment_ids".to_string(), Value::from_vec(attachment_commands));
            let mut notify_kwargs = Object::new();
            notify_kwargs.insert("invoice".to_string(), move_ids);
            notify_kwargs.insert("mail_params".to_string(), Value::Object(mail_params));
            journal.with_context(notify_context).call("_notify_invoice_subscribers", &[], &notify_kwargs).await
        };
        // except Exception: _logger.exception("Failed notifying subscribers for move %s", move.id)
        if let Err(err) = notified.await {
            odoo::logging::Logger::new(LOGGER_NAME).error(format!(
                "Failed notifying subscribers for move {}: {err}",
                int_id_of(move_, "the move").map(|id| id.to_string()).unwrap_or_else(|_| "()".to_string()),
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `_send_notifications_to_partners` (account_move_send.py:540-565).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_send_notifications_to_partners(self, moves_grouped_by_author_partner_id, is_success=True)`
    /// (`@api.model`, account_move_send.py:541): the partner groups travel as
    /// a list of `(partner_id, [move_ids...])` pairs.
    pub async fn _send_notifications_to_partners(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let groups_value: Value = p.get("moves_grouped_by_author_partner_id", Value::Bool(false))?;
        let is_success: bool = p.get("is_success", true)?;
        p.done()?;
        let mut groups: IntGroups = Vec::new();
        for pair in groups_value.as_slice().unwrap_or_default() {
            let parts = pair
                .as_slice()
                .filter(|parts| parts.len() == 2)
                .ok_or_else(|| OdooError::internal("the partner groups must be a list of (partner_id, move_ids) pairs"))?;
            let partner_id = parts[0]
                .as_i64()
                .ok_or_else(|| OdooError::internal("the partner group key must be an integer"))?;
            let move_ids = parts[1].as_slice().unwrap_or_default().to_vec();
            groups.push((partner_id, move_ids));
        }
        send_notifications_to_partners_impl(recs, &groups, is_success).await?;
        Ok(Ret::None)
    }
}

/// The body of `_send_notifications_to_partners` (account_move_send.py:541),
/// on the typed shapes.
pub(crate) async fn send_notifications_to_partners_impl(
    recs: &Records,
    moves_grouped_by_author_partner_id: &IntGroups,
    is_success: bool,
) -> OdooResult<()> {
    if moves_grouped_by_author_partner_id.is_empty() {
        return Ok(());
    }
    // def get_account_notification(move_ids, is_success): ... ['account_notification', {...}]
    let build_notification = |move_ids: &[Value]| -> Object {
        let mut action_button = Object::new();
        action_button.insert("name".to_string(), v!("Open"));
        action_button.insert(
            "action_name".to_string(),
            if is_success { v!("Sent invoices") } else { v!("Invoices in error") },
        );
        action_button.insert("model".to_string(), v!("account.move"));
        action_button.insert("res_ids".to_string(), Value::from_vec(move_ids.to_vec()));
        let mut payload = Object::new();
        payload.insert("type".to_string(), if is_success { v!("success") } else { v!("warning") });
        payload.insert(
            "title".to_string(),
            if is_success { v!("Invoices sent") } else { v!("Invoices in error") },
        );
        payload.insert(
            "message".to_string(),
            if is_success {
                v!("Invoices sent successfully.")
            } else {
                v!("One or more invoices couldn't be processed.")
            },
        );
        payload.insert("action_button".to_string(), Value::Object(action_button));
        payload
    };
    let partner_model = recs.model("res.partner");
    for (partner_id, move_ids) in moves_grouped_by_author_partner_id {
        // partner = ResPartner.browse(partner_id)
        // partner._bus_send(*get_account_notification(move_ids, is_success))
        let partner = partner_model.browse(vec![odoo_orm::identifiers::Id::Db(*partner_id)]);
        partner
            .call(
                "_bus_send",
                &[v!("account_notification"), Value::Object(build_notification(move_ids))],
                &Object::new(),
            )
            .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `_send_mail` / `_get_mail_layout` / `_get_mail_params`
// (account_move_send.py:567-631).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_send_mail(self, move, mail_template, **kwargs)` (`@api.model`,
    /// account_move_send.py:568): send the journal entry passed as parameter
    /// by mail.
    pub async fn _send_mail(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let mail_template_value: Value = p.get("mail_template", Value::Bool(false))?;
        let (remaining_args, mail_kwargs) = p.remaining(); // **kwargs
        if !remaining_args.is_empty() {
            return Err(OdooError::internal(format!(
                "_send_mail() got {} unexpected positional argument(s)",
                remaining_args.len()
            )));
        }
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let mail_template = browse_arg(recs, "mail.template", &mail_template_value);
        send_mail_impl(recs, &move_, &mail_template, &mail_kwargs).await?;
        Ok(Ret::None)
    }
}

/// The body of `_send_mail` (account_move_send.py:568), on the typed shapes.
pub(crate) async fn send_mail_impl(
    recs: &Records,
    move_: &Records,
    mail_template: &Records,
    mail_kwargs: &Object,
) -> OdooResult<()> {
    // move_.with_context(email_notification_allow_footer=True,
    //         disable_attachment_import=True, no_document=True).message_post(
    //         message_type='comment', **kwargs,
    //         email_layout_xmlid=self._get_mail_layout(),
    //         email_add_signature=not mail_template,
    //         mail_auto_delete=mail_template.auto_delete,
    //         mail_server_id=mail_template.mail_server_id.id,
    //         reply_to_force_new=False)
    let mut message_kwargs = mail_kwargs.clone();
    message_kwargs.insert("message_type".to_string(), v!("comment"));
    // self._get_mail_layout() — a virtual call, as the Python
    let mail_layout = call_optional_value(recs.call("_get_mail_layout", &[], &Object::new()).await?);
    message_kwargs.insert("email_layout_xmlid".to_string(), mail_layout);
    message_kwargs.insert("email_add_signature".to_string(), Value::from(mail_template.is_empty()));
    message_kwargs.insert("mail_auto_delete".to_string(), mail_template.get("auto_delete").await?);
    message_kwargs.insert(
        "mail_server_id".to_string(),
        m2o_id_value(&mail_template.recs("mail_server_id").await?),
    );
    message_kwargs.insert("reply_to_force_new".to_string(), v!(false));
    let mut post_context = Object::new();
    post_context.insert("email_notification_allow_footer".to_string(), v!(true));
    post_context.insert("disable_attachment_import".to_string(), v!(true));
    post_context.insert("no_document".to_string(), v!(true));
    let new_message = super::shared::call_recs(
        move_
            .with_context(post_context)
            .call("message_post", &[], &message_kwargs)
            .await?,
        &recs.model("mail.message"),
    );
    // Prevent duplicated attachments linked to the invoice.
    let attachment_ids = new_message.recs("attachment_ids").await?;
    attachment_ids.invalidate_recordset(Some(&["res_id", "res_model"]), false).await?;
    // if new_message.attachment_ids.ids:
    //         self.env.cr.execute("UPDATE ir_attachment SET res_id = NULL WHERE id IN %s",
    //                 [tuple(new_message.attachment_ids.ids)])
    let attachment_db_ids: Vec<i64> = attachment_ids.int_ids()?;
    if !attachment_db_ids.is_empty() {
        recs.env()
            .cr()
            .execute(
                "UPDATE ir_attachment SET res_id = NULL WHERE id IN %s",
                &[Value::Tuple(attachment_db_ids.iter().map(|id| Value::Int(*id)).collect())],
            )
            .await?;
    }
    // new_message.attachment_ids.write({
    //         'res_model': new_message._name, 'res_id': new_message.id})
    let mut attachment_vals = Object::new();
    attachment_vals.insert("res_model".to_string(), v!("mail.message")); // new_message._name
    attachment_vals.insert("res_id".to_string(), Value::Int(int_id_of(&new_message, "the message")?));
    attachment_ids.write(attachment_vals).await?;
    Ok(())
}

odoo_orm::method! {
    /// `_get_mail_layout(self)` (`@api.model`, account_move_send.py:596).
    pub async fn _get_mail_layout(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!("mail.mail_notification_layout_with_responsible_signature")))
    }
}

odoo_orm::method! {
    /// `_get_mail_params(self, move, move_data)` (`@api.model`,
    /// account_move_send.py:600): the parameters of `message_post` for the
    /// move.
    pub async fn _get_mail_params(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let move_data_value: Value = p.get("move_data", Value::Bool(false))?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let move_data = Object::from_value(&move_data_value)?;
        let params = get_mail_params_impl(recs, &move_, &move_data).await?;
        Ok(Ret::Value(Value::Object(params)))
    }
}

/// The body of `_get_mail_params` (account_move_send.py:600), on the typed
/// shapes: the message_post parameters, or an empty dict.
pub(crate) async fn get_mail_params_impl(
    recs: &Records,
    move_: &Records,
    move_data: &Object,
) -> OdooResult<Object> {
    // mail_attachments_widget = move_data.get('mail_attachments_widget') — the
    // comprehension below iterates it, a missing key is Python's TypeError
    let mail_attachments_widget = move_data
        .get("mail_attachments_widget")
        .and_then(Value::as_slice)
        .ok_or_else(|| OdooError::internal(
            "TypeError: 'NoneType' object is not iterable (the move data has no 'mail_attachments_widget')",
        ))?;
    // seen_attachment_ids = OrderedSet()
    // to_exclude = {x['name'] for x in mail_attachments_widget if x.get('skip')}
    let mut seen_attachment_ids: Vec<i64> = Vec::new();
    let mut to_exclude: Vec<String> = Vec::new();
    for widget in mail_attachments_widget {
        if value_get_truthy(widget, "skip") {
            let name = widget
                .get("name")
                .ok_or_else(|| OdooError::internal("KeyError: 'name' in the attachment widget"))?
                .to_string();
            if !to_exclude.contains(&name) {
                to_exclude.push(name);
            }
        }
    }
    // for attachment_data in self._get_invoice_extra_attachments_data(move) + mail_attachments_widget:
    let move_ids = rec_ids_value(move_)?;
    let extra_data = call_value(recs.call("_get_invoice_extra_attachments_data", &[move_ids], &Object::new()).await?);
    let mut attachment_data_items: Vec<Value> = extra_data.as_slice().unwrap_or_default().to_vec();
    attachment_data_items.extend(mail_attachments_widget.iter().cloned());
    for attachment_data in &attachment_data_items {
        let name = attachment_data
            .get("name")
            .ok_or_else(|| OdooError::internal("KeyError: 'name' in the attachment data"))?
            .to_string();
        // if attachment_data['name'] in to_exclude and not attachment_data.get('manual'):
        if to_exclude.contains(&name) && !value_get_truthy(attachment_data, "manual") {
            continue;
        }
        // try: attachment_id = int(attachment_data['id'])
        // except ValueError: continue
        let attachment_id = attachment_data
            .get("id")
            .and_then(Value::as_i64);
        let Some(attachment_id) = attachment_id else { continue };
        if !seen_attachment_ids.contains(&attachment_id) {
            seen_attachment_ids.push(attachment_id);
        }
    }
    // mail_attachments = [(attachment.name, attachment.raw) for attachment in
    //         self.env['ir.attachment'].browse(list(seen_attachment_ids)).exists()]
    let attachments = recs
        .model("ir.attachment")
        .browse(seen_attachment_ids.iter().map(|id| odoo_orm::identifiers::Id::Db(*id)).collect::<Vec<_>>())
        .exists()
        .await?;
    let mut mail_attachments: Vec<Value> = Vec::new();
    for attachment in attachments.iter() {
        mail_attachments.push(Value::Tuple(vec![
            attachment.get("name").await?,
            attachment.get("raw").await?,
        ]));
    }
    let mut params = Object::new();
    params.insert(
        "author_id".to_string(),
        move_data
            .get("author_partner_id")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'author_partner_id' in the move data"))?,
    );
    params.insert(
        "body".to_string(),
        move_data
            .get("mail_body")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'mail_body' in the move data"))?,
    );
    params.insert(
        "subject".to_string(),
        move_data
            .get("mail_subject")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'mail_subject' in the move data"))?,
    );
    params.insert(
        "partner_ids".to_string(),
        move_data
            .get("mail_partner_ids")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'mail_partner_ids' in the move data"))?,
    );
    params.insert("attachments".to_string(), Value::from_vec(mail_attachments));
    // if move_data.get('reply_to'): params['reply_to'] = move_data['reply_to']
    if get_truthy(move_data, "reply_to") {
        params.insert("reply_to".to_string(), move_data.get("reply_to").cloned().unwrap_or(Value::Null));
    }
    Ok(params)
}

// ---------------------------------------------------------------------------
// `_generate_dynamic_reports` / `_send_mails` (account_move_send.py:633-707).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_generate_dynamic_reports(self, moves_data)` (`@api.model`,
    /// account_move_send.py:634): generate the dynamic reports of the
    /// attachment widgets, create their attachments and add them to the
    /// widgets.
    ///
    /// The registered form takes the `(move_ids, vals)` pairs of
    /// [`MovesData`] and returns the updated dict (Python extends the widget
    /// lists of the caller's dicts in place).
    pub async fn _generate_dynamic_reports(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_data_value: Value = p.get("moves_data", Value::Bool(false))?;
        p.done()?;
        let mut moves_data = MovesData::from_value(&moves_data_value, &recs.model("account.move"))?;
        generate_dynamic_reports_impl(recs, &mut moves_data).await?;
        Ok(Ret::Value(moves_data.to_value()?))
    }
}

/// The body of `_generate_dynamic_reports` (account_move_send.py:634), on the
/// typed shapes.
pub(crate) async fn generate_dynamic_reports_impl(
    recs: &Records,
    moves_data: &mut MovesData,
) -> OdooResult<()> {
    for index in 0..moves_data.len() {
        let has_widget = get_truthy(&moves_data.entry(index).1, "mail_attachments_widget");
        let (move_, move_data) = moves_data.entry_mut(index);
        // mail_attachments_widget = move_data.get('mail_attachments_widget', [])
        let widget_list: Vec<Value> = match move_data.get("mail_attachments_widget") {
            Some(Value::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        // dynamic_reports = [attachment_widget for attachment_widget in mail_attachments_widget
        //         if attachment_widget.get('dynamic_report') and not attachment_widget.get('skip')]
        let dynamic_reports: Vec<Value> = widget_list
            .iter()
            .filter(|widget| {
                widget.get("dynamic_report").is_some_and(|value| value.is_truthy())
                    && !widget.get("skip").is_some_and(|value| value.is_truthy())
            })
            .cloned()
            .collect();
        let mut attachments_to_create: Vec<Object> = Vec::new();
        for dynamic_report in &dynamic_reports {
            // content, _report_format = self.env['ir.actions.report']
            //         .with_company(move.company_id)
            //         .with_context(from_account_move_send=True)
            //         ._render(dynamic_report['dynamic_report'], move.ids)
            let company = move_.recs("company_id").await?;
            let report = recs
                .model("ir.actions.report")
                .with_company(&company)
                .await?
                .with_context(vals!({"from_account_move_send": true}));
            let report_name = dynamic_report
                .get("dynamic_report")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'dynamic_report' in the attachment widget"))?;
            let rendered = call_value(report.call("_render", &[report_name, ids_value_list(move_)], &Object::new()).await?);
            let content = rendered
                .idx(0)
                .cloned()
                .ok_or_else(|| OdooError::internal("ir.actions.report._render did not return a pair"))?;
            let mut attachment_vals = Object::new();
            attachment_vals.insert("raw".to_string(), content);
            attachment_vals.insert(
                "name".to_string(),
                dynamic_report
                    .get("name")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: 'name' in the attachment widget"))?,
            );
            attachment_vals.insert("mimetype".to_string(), v!("application/pdf"));
            attachment_vals.insert("res_model".to_string(), v!("account.move")); // move._name
            attachment_vals.insert("res_id".to_string(), Value::Int(int_id_of(move_, "the move")?));
            attachments_to_create.push(attachment_vals);
        }
        // attachments = self.env['ir.attachment'].create(attachments_to_create)
        let attachments = if attachments_to_create.is_empty() {
            recs.model("ir.attachment").browse(())
        } else {
            recs.model("ir.attachment").create(attachments_to_create).await?
        };
        // mail_attachments_widget += [{...} for attachment in attachments] — a
        // Python in-place `+=` on the list stored in the move data (kept only
        // when the key exists, like the Python `.get(..., [])` default)
        if has_widget {
            let mut widget_values: Vec<Value> = match move_data.get("mail_attachments_widget") {
                Some(Value::Array(items)) => items.clone(),
                _ => Vec::new(),
            };
            for attachment in attachments.iter() {
                let mut entry = Object::new();
                entry.insert("id".to_string(), m2o_id_value(&attachment));
                entry.insert("name".to_string(), attachment.get("name").await?);
                entry.insert("mimetype".to_string(), v!("application/pdf"));
                entry.insert("placeholder".to_string(), v!(false));
                entry.insert("protect_from_deletion".to_string(), v!(true));
                widget_values.push(Value::Object(entry));
            }
            move_data.insert("mail_attachments_widget".to_string(), Value::from_vec(widget_values));
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_send_mails(self, moves_data)` (`@api.model`, account_move_send.py:670):
    /// send the mails of the moves whose data are given.
    pub async fn _send_mails(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_data_value: Value = p.get("moves_data", Value::Bool(false))?;
        p.done()?;
        let mut moves_data = MovesData::from_value(&moves_data_value, &recs.model("account.move"))?;
        send_mails_impl(recs, &mut moves_data).await?;
        Ok(Ret::None)
    }
}

/// The body of `_send_mails` (account_move_send.py:670), on the typed shapes.
pub(crate) async fn send_mails_impl(recs: &Records, moves_data: &mut MovesData) -> OdooResult<()> {
    // subtype = self.env.ref('mail.mt_comment')
    let subtype = recs
        .env()
        .ref_("mail.mt_comment", true)
        .await?
        .ok_or_else(|| OdooError::internal("No record found for unique ID mail.mt_comment."))?;
    // self._generate_dynamic_reports(moves_data) — the mutating convention:
    // the registered form returns the updated dict
    let updated = call_optional_value(
        recs.call("_generate_dynamic_reports", &[moves_data.to_value()?], &Object::new()).await?,
    );
    if updated.is_truthy() {
        let refreshed = MovesData::from_value(&updated, &recs.model("account.move"))?;
        moves_data.merge(&refreshed);
    }
    for index in 0..moves_data.len() {
        let (move_, move_data) = moves_data.entry(index);
        // if move.partner_id.email or move_data.get('mail_partner_ids'):
        let partner_email = move_.recs("partner_id").await?.get("email").await?;
        let has_mail_partners = get_truthy(move_data, "mail_partner_ids");
        if !partner_email.is_truthy() && !has_mail_partners {
            continue;
        }
        // mail_template = move_data['mail_template']; mail_lang = move_data['mail_lang']
        let mail_template_ids = move_data
            .get("mail_template")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'mail_template' in the move data"))?;
        let mail_template = browse_arg(recs, "mail.template", &mail_template_ids);
        let mail_lang = move_data
            .get("mail_lang")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'mail_lang' in the move data"))?;
        let move_ids = rec_ids_value(move_)?;
        // mail_params = self._get_mail_params(move_, move_data)
        let mail_params_value = call_value(
            recs
                .call("_get_mail_params", &[move_ids.clone(), Value::Object(move_data.clone())], &Object::new())
                .await?,
        );
        // if not mail_params: continue
        if !mail_params_value.is_truthy() {
            continue;
        }
        let mut mail_params = Object::from_value(&mail_params_value)?;
        // if move_data.get('proforma_pdf_attachment'):
        if get_truthy(move_data, "proforma_pdf_attachment") {
            let proforma_ids = move_data.get("proforma_pdf_attachment").cloned().unwrap_or(Value::Null);
            let attachment = browse_arg(recs, "ir.attachment", &proforma_ids);
            attachment.ensure_one()?;
            // mail_params['attachments'].append((attachment.name, attachment.raw))
            let attachments_list = mail_params
                .get_mut("attachments")
                .and_then(Value::as_array_mut)
                .ok_or_else(|| OdooError::internal("KeyError: 'attachments' in the mail params"))?;
            attachments_list.push(Value::Tuple(vec![
                attachment.get("name").await?,
                attachment.get("raw").await?,
            ]));
        }
        // author_id = mail_params.pop('author_id', False)
        let author_id = mail_params.shift_remove("author_id").unwrap_or(Value::Bool(false));
        // email_from = self._get_mail_default_field_value_from_template(
        //         mail_template, mail_lang, move, 'email_from')
        let mut email_from_kwargs = Object::new();
        email_from_kwargs.insert("field".to_string(), v!("email_from"));
        let email_from = call_optional_value(
            recs
                .call(
                    "_get_mail_default_field_value_from_template",
                    &[mail_template_ids.clone(), mail_lang.clone(), move_ids.clone()],
                    &email_from_kwargs,
                )
                .await?,
        );
        // if email_from or not author_id:
        //         author_id, email_from = move._message_compute_author(email_from=email_from)
        let mut author_id = author_id;
        let mut email_from = email_from;
        if email_from.is_truthy() || !author_id.is_truthy() {
            let mut compute_kwargs = Object::new();
            compute_kwargs.insert("email_from".to_string(), email_from);
            let computed = call_value(move_.call("_message_compute_author", &[], &compute_kwargs).await?);
            let parts = computed
                .as_slice()
                .filter(|parts| parts.len() == 2)
                .ok_or_else(|| OdooError::internal("account.move._message_compute_author did not return a pair"))?;
            author_id = parts[0].clone();
            email_from = parts[1].clone();
        }
        // model_description = move_.with_context(lang=mail_lang).type_name
        let mut lang_context = Object::new();
        lang_context.insert("lang".to_string(), mail_lang);
        let model_description = move_.with_context(lang_context).get("type_name").await?;
        // self._send_mail(move, mail_template, author_id=author_id,
        //         subtype_id=subtype.id, model_description=model_description,
        //         notify_author_mention=True, email_from=email_from, **mail_params)
        let mut send_kwargs = mail_params;
        send_kwargs.insert("author_id".to_string(), author_id);
        send_kwargs.insert("subtype_id".to_string(), m2o_id_value(&subtype));
        send_kwargs.insert("model_description".to_string(), model_description);
        send_kwargs.insert("notify_author_mention".to_string(), v!(true));
        send_kwargs.insert("email_from".to_string(), email_from);
        send_mail_impl(recs, move_, &mail_template, &send_kwargs).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `_can_commit` / the web-service hooks (account_move_send.py:709-726).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_can_commit(self)` (`@api.model`, account_move_send.py:710): helper to
    /// know if we can commit the current transaction or not. :return: True if
    /// commit is accepted, False otherwise.
    pub async fn _can_commit(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::from(can_commit_impl())))
    }
}

/// The body of `_can_commit` (account_move_send.py:710). Deviation: the
/// `modules.module.current_test` seam lives in the odoo-modules/odoo-tests
/// crates, above this addon, so only `tools.config['test_enable']` is
/// readable here (see the status file).
pub(crate) fn can_commit_impl() -> bool {
    !odoo::config::config().test_enable
}

odoo_orm::method! {
    /// `_call_web_service_before_invoice_pdf_render(self, invoices_data)`
    /// (`@api.model`, account_move_send.py:716) — TO OVERRIDE: call a web
    /// service before the pdfs are rendered.
    pub async fn _call_web_service_before_invoice_pdf_render(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_call_web_service_after_invoice_pdf_render(self, invoices_data)`
    /// (`@api.model`, account_move_send.py:722) — TO OVERRIDE: call a web
    /// service after the pdfs are rendered.
    pub async fn _call_web_service_after_invoice_pdf_render(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_generate_invoice_documents` / `_generate_invoice_fallback_documents`
// (account_move_send.py:728-815).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_generate_invoice_documents(self, invoices_data, allow_fallback_pdf=False)`
    /// (`@api.model`, account_move_send.py:729): generate the invoice PDF and
    /// electronic documents.
    ///
    /// The registered form takes the `(move_ids, vals)` pairs of
    /// [`MovesData`] and returns the updated dict.
    pub async fn _generate_invoice_documents(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let invoices_data_value: Value = p.get("invoices_data", Value::Bool(false))?;
        let allow_fallback_pdf: bool = p.get("allow_fallback_pdf", false)?;
        p.done()?;
        let mut invoices_data = MovesData::from_value(&invoices_data_value, &recs.model("account.move"))?;
        generate_invoice_documents_impl(recs, &mut invoices_data, allow_fallback_pdf).await?;
        Ok(Ret::Value(invoices_data.to_value()?))
    }
}

/// The body of `_generate_invoice_documents` (account_move_send.py:729), on
/// the typed shapes.
pub(crate) async fn generate_invoice_documents_impl(
    recs: &Records,
    invoices_data: &mut MovesData,
    allow_fallback_pdf: bool,
) -> OdooResult<()> {
    // for invoice, invoice_data in invoices_data.items():
    //     self._hook_invoice_document_before_pdf_report_render(invoice, invoice_data)
    //     invoice_data['blocking_error'] = invoice_data.get('error') and not (
    //             allow_fallback_pdf and invoice_data.get('error_but_continue'))
    //     invoice_data['error_but_continue'] = allow_fallback_pdf and invoice_data.get('error_but_continue')
    for index in 0..invoices_data.len() {
        let (invoice, invoice_data) = invoices_data.entry_mut(index);
        let invoice_ids = rec_ids_value(invoice)?;
        let mut hook_kwargs = Object::new();
        hook_kwargs.insert("invoice_data".to_string(), Value::Object(invoice_data.clone()));
        recs.call("_hook_invoice_document_before_pdf_report_render", &[invoice_ids], &hook_kwargs).await?;
        let error = invoice_data.get("error").cloned().unwrap_or(Value::Null);
        let blocking_error = if error.is_truthy() {
            Value::Bool(!(allow_fallback_pdf && get_truthy(invoice_data, "error_but_continue")))
        } else {
            error
        };
        invoice_data.insert("blocking_error".to_string(), blocking_error);
        let error_but_continue = if allow_fallback_pdf {
            invoice_data.get("error_but_continue").cloned().unwrap_or(Value::Null)
        } else {
            Value::Bool(false)
        };
        invoice_data.insert("error_but_continue".to_string(), error_but_continue);
    }
    // invoices_data_web_service = {... if not invoice_data.get('error')}
    let web_service_selection: Vec<usize> = (0..invoices_data.len())
        .filter(|&index| !get_truthy(&invoices_data.entry(index).1, "error"))
        .collect();
    if !web_service_selection.is_empty() {
        // self._call_web_service_before_invoice_pdf_render(invoices_data_web_service)
        recs
            .call(
                "_call_web_service_before_invoice_pdf_render",
                &[invoices_data.subset_value(&web_service_selection)?],
                &Object::new(),
            )
            .await?;
    }
    // invoices_data_pdf = {... if not invoice_data.get('error')
    //         or invoice_data.get('error_but_continue')}
    let pdf_selection: Vec<usize> = (0..invoices_data.len())
        .filter(|&index| {
            let (_, data) = invoices_data.entry(index);
            !get_truthy(data, "error") || get_truthy(data, "error_but_continue")
        })
        .collect();
    // Use batch to avoid memory error
    // batch_size = self.env['ir.config_parameter'].sudo().get_int(
    //         'account.pdf_generation_batch') or 80
    let batch_size = super::defaults::or_value(
        call_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_int", &[v!("account.pdf_generation_batch")], &Object::new())
                .await?,
        ),
        v!(80),
    )
    .to_i64()
    .ok_or_else(|| OdooError::internal("int(account.pdf_generation_batch) is not an integer"))?;
    // batches built when len(pdf_to_generate) > int(batch_size), like Python
    let mut batches: Vec<Vec<usize>> = Vec::new();
    let mut current_batch: Vec<usize> = Vec::new();
    for &index in &pdf_selection {
        let (invoice, invoice_data) = invoices_data.entry(index);
        // we don't regenerate pdf if it already exists
        if !get_truthy(invoice_data, "error") && !invoice.get("invoice_pdf_report_id").await?.is_truthy() {
            current_batch.push(index);
            if (current_batch.len() as i64) > batch_size {
                batches.push(std::mem::take(&mut current_batch));
            }
        }
    }
    if !current_batch.is_empty() {
        batches.push(current_batch);
    }
    for batch in &batches {
        // self._prepare_invoice_pdf_report(batch) — the mutating convention:
        // the registered form returns the updated dict
        let updated = call_optional_value(
            recs
                .call("_prepare_invoice_pdf_report", &[invoices_data.subset_value(batch)?], &Object::new())
                .await?,
        );
        if updated.is_truthy() {
            let refreshed = MovesData::from_value(&updated, &recs.model("account.move"))?;
            invoices_data.merge(&refreshed);
        }
    }
    for &index in &pdf_selection {
        let (invoice, invoice_data) = invoices_data.entry(index);
        if !get_truthy(invoice_data, "error") && !invoice.get("invoice_pdf_report_id").await?.is_truthy() {
            let mut hook_kwargs = Object::new();
            hook_kwargs.insert("invoice_data".to_string(), Value::Object(invoice_data.clone()));
            recs
                .call(
                    "_hook_invoice_document_after_pdf_report_render",
                    &[rec_ids_value(invoice)?],
                    &hook_kwargs,
                )
                .await?;
        }
    }
    // Cleanup the error if we don't want to block the regular pdf generation.
    if allow_fallback_pdf {
        // invoices_data_pdf_error = {... if invoice_data.get('pdf_attachment_values')
        //         and invoice_data.get('error')}
        let pdf_error_selection: Vec<usize> = (0..invoices_data.len())
            .filter(|&index| {
                let (_, data) = invoices_data.entry(index);
                get_truthy(data, "pdf_attachment_values") && get_truthy(data, "error")
            })
            .collect();
        if !pdf_error_selection.is_empty() {
            // self._hook_if_errors(invoices_data_pdf_error, allow_raising=not allow_fallback_pdf)
            let mut errors_kwargs = Object::new();
            errors_kwargs.insert("allow_raising".to_string(), Value::from(!allow_fallback_pdf));
            recs
                .call(
                    "_hook_if_errors",
                    &[invoices_data.subset_value(&pdf_error_selection)?],
                    &errors_kwargs,
                )
                .await?;
        }
    }
    // Web-service after the PDF generation.
    let web_service_selection: Vec<usize> = (0..invoices_data.len())
        .filter(|&index| !get_truthy(&invoices_data.entry(index).1, "error"))
        .collect();
    if !web_service_selection.is_empty() {
        // self._call_web_service_after_invoice_pdf_render(invoices_data_web_service)
        recs
            .call(
                "_call_web_service_after_invoice_pdf_render",
                &[invoices_data.subset_value(&web_service_selection)?],
                &Object::new(),
            )
            .await?;
    }
    // Create and link the generated documents to the invoice if the
    // web-service didn't failed.
    // invoices_to_link = {... if not invoice_data.get('error') or allow_fallback_pdf}
    let to_link_selection: Vec<usize> = (0..invoices_data.len())
        .filter(|&index| {
            let (_, data) = invoices_data.entry(index);
            !get_truthy(data, "error") || allow_fallback_pdf
        })
        .collect();
    // self._link_invoice_documents(invoices_to_link)
    recs
        .call("_link_invoice_documents", &[invoices_data.subset_value(&to_link_selection)?], &Object::new())
        .await?;
    Ok(())
}

odoo_orm::method! {
    /// `_generate_invoice_fallback_documents(self, invoices_data)`
    /// (`@api.model`, account_move_send.py:805): generate the proforma PDF of
    /// the invoices whose documents failed.
    ///
    /// The registered form takes the `(move_ids, vals)` pairs of
    /// [`MovesData`] and returns the updated dict.
    pub async fn _generate_invoice_fallback_documents(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let invoices_data_value: Value = p.get("invoices_data", Value::Bool(false))?;
        p.done()?;
        let mut invoices_data = MovesData::from_value(&invoices_data_value, &recs.model("account.move"))?;
        generate_invoice_fallback_documents_impl(recs, &mut invoices_data).await?;
        Ok(Ret::Value(invoices_data.to_value()?))
    }
}

/// The body of `_generate_invoice_fallback_documents`
/// (account_move_send.py:805), on the typed shapes.
pub(crate) async fn generate_invoice_fallback_documents_impl(
    recs: &Records,
    invoices_data: &mut MovesData,
) -> OdooResult<()> {
    for index in 0..invoices_data.len() {
        let (invoice, invoice_data) = invoices_data.entry_mut(index);
        // if not invoice.invoice_pdf_report_id and invoice_data.get('error'):
        if invoice.get("invoice_pdf_report_id").await?.is_truthy() || !get_truthy(invoice_data, "error") {
            continue;
        }
        // invoice_data.pop('error')
        let _ = invoice_data.shift_remove("error");
        // self._prepare_invoice_proforma_pdf_report(invoice, invoice_data) — the
        // mutating convention: the registered form returns the updated dict
        let mut proforma_kwargs = Object::new();
        proforma_kwargs.insert("invoice_data".to_string(), Value::Object(invoice_data.clone()));
        let updated = call_optional_value(
            recs
                .call(
                    "_prepare_invoice_proforma_pdf_report",
                    &[rec_ids_value(invoice)?],
                    &proforma_kwargs,
                )
                .await?,
        );
        if updated.is_truthy() {
            let refreshed = Object::from_value(&updated)?;
            *invoice_data = refreshed;
        }
        let (invoice, invoice_data) = invoices_data.entry_mut(index);
        let mut hook_kwargs = Object::new();
        hook_kwargs.insert("invoice_data".to_string(), Value::Object(invoice_data.clone()));
        recs
            .call(
                "_hook_invoice_document_after_pdf_report_render",
                &[rec_ids_value(invoice)?],
                &hook_kwargs,
            )
            .await?;
        // invoice_data['proforma_pdf_attachment'] = self.env['ir.attachment']
        //         .create(invoice_data.pop('proforma_pdf_attachment_values'))
        let proforma_values = invoice_data
            .shift_remove("proforma_pdf_attachment_values")
            .ok_or_else(|| OdooError::internal("KeyError: 'proforma_pdf_attachment_values' in the invoice data"))?;
        let created = recs
            .model("ir.attachment")
            .create(vec![Object::from_value(&proforma_values)?])
            .await?;
        invoice_data.insert("proforma_pdf_attachment".to_string(), m2o_id_value(&created));
    }
    Ok(())
}
