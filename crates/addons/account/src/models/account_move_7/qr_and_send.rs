//! The QR-code and sending machinery of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 7659-7827): the QR
//! generation, the send wizards, the PDF proforma, the legal documents, the
//! main-attachment override and the report filenames.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{call_recs, call_value, ids_of_value, ids_value, recs_of_value};

method! {
    /// `_generate_qr_code(self, silent_errors=False)` (account_move.py:7659):
    /// generates and returns a QR-code generation URL for this invoice,
    /// raising an error message if something is misconfigured.
    ///
    /// The chosen QR generation method is the one set in qr_method field if
    /// there is one, or the first eligible one found. If this search had to
    /// be performed and an eligible method was found, qr_method field is set
    /// to this method before returning the URL. If no eligible QR method
    /// could be found, we return None.
    pub async fn _generate_qr_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let silent_errors: bool = p.get("silent_errors", false)?;
        p.done()?;
        recs.ensure_one()?;

        if !recs.get("display_qr_code").await?.is_truthy() {
            return Ok(Ret::Value(Value::Null));
        }

        let partner = recs.recs("partner_id").await?;
        let currency = recs.recs("currency_id").await?;
        let partner_bank = recs.recs("partner_bank_id").await?;
        let mut qr_code_method = recs.get("qr_code_method").await?;
        if qr_code_method.is_truthy() {
            // If the user set a qr code generator manually, we check that we can use it
            let error_msg = call_value(
                partner_bank
                    .call(
                        "_get_error_messages_for_qr",
                        &[qr_code_method.clone(), ids_value(&partner), ids_value(&currency)],
                        &Object::new(),
                    )
                    .await?,
            );
            if error_msg.is_truthy() {
                return Err(OdooError::user(error_msg.to_string()));
            }
        } else {
            // Else we find one that's eligible and assign it to the invoice
            let available_methods = call_value(
                recs
                    .model("res.partner.bank")
                    .call("get_available_qr_methods_in_sequence", &[], &Object::new())
                    .await?,
            );
            for candidate in available_methods.as_slice().unwrap_or(&[]) {
                let candidate_method = candidate
                    .as_slice()
                    .and_then(|tuple| tuple.first())
                    .ok_or_else(|| {
                        OdooError::internal(
                            "get_available_qr_methods_in_sequence() must return (method, name) pairs",
                        )
                    })?;
                let error_msg = call_value(
                    partner_bank
                        .call(
                            "_get_error_messages_for_qr",
                            &[candidate_method.clone(), ids_value(&partner), ids_value(&currency)],
                            &Object::new(),
                        )
                        .await?,
                );
                if !error_msg.is_truthy() {
                    qr_code_method = candidate_method.clone();
                    break;
                }
            }
        }

        if !qr_code_method.is_truthy() {
            // No eligible method could be found; we can't generate the QR-code
            return Ok(Ret::Value(Value::Null));
        }

        let payment_reference = recs.get("payment_reference").await?;
        // unstruct_ref = self.payment_reference or self.name
        let unstruct_ref = if payment_reference.is_truthy() {
            payment_reference
        } else {
            recs.get("name").await?
        };
        let amount_residual = recs.get("amount_residual").await?.to_f64().unwrap_or(0.0);
        let rslt = call_value(
            partner_bank
                .call(
                    "build_qr_code_base64",
                    &[
                        Value::from(amount_residual),
                        unstruct_ref,
                        recs.get("payment_reference").await?,
                        ids_value(&currency),
                        ids_value(&partner),
                        qr_code_method.clone(),
                    ],
                    &vals! {"silent_errors": silent_errors},
                )
                .await?,
        );

        // We only set qr_code_method after generating the url; otherwise, it
        // could be set even in case of a failure in the QR code generation
        // (which would change the field, but not refresh UI, making the
        // displayed data inconsistent with db)
        recs.set("qr_code_method", qr_code_method).await?;

        Ok(Ret::Value(rslt))
    }
}

method! {
    /// `_generate_portal_payment_qr(self)` (account_move.py:7701): this
    /// method is designed to prevent traceback. A traceback occurs when
    /// `account.payment` is not installed, and the user attempts to preview
    /// or print the invoice.
    pub async fn _generate_portal_payment_qr(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(Value::Null))
    }
}

method! {
    /// `_get_portal_payment_link(self)` (account_move.py:7708): this method
    /// is designed to prevent traceback. A traceback occurs when
    /// `account.payment` is not installed, and the user attempts to preview
    /// or print the invoice.
    pub async fn _get_portal_payment_link(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(Value::Null))
    }
}

method! {
    /// `_generate_and_send(self, force_synchronous=True, allow_fallback_pdf=True, **custom_settings)`
    /// (account_move.py:7715): generate the pdf and electronic format(s) for
    /// the current invoices and send them given default settings (on partner
    /// or company) or given provided custom_settings.
    ///
    /// :param force_synchronous: whether to process (as)synchronously (! only relevant for batch sending (multiple invoices))
    /// :param allow_fallback_pdf: In case of error when generating the documents for invoices, generate a
    ///                            proforma PDF report instead.
    /// :param custom_settings: custom settings to create the wizard (! only relevant for single sending (one invoice))
    pub async fn _generate_and_send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let force_synchronous: bool = p.get("force_synchronous", true)?;
        let allow_fallback_pdf: bool = p.get("allow_fallback_pdf", true)?;
        let (remaining_args, custom_settings) = p.remaining();
        if !remaining_args.is_empty() {
            return Err(OdooError::internal(
                "_generate_and_send() got unexpected positional argument(s) for **custom_settings",
            ));
        }
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        let active_ids = Value::from_vec(recs.int_ids()?);
        if recs.len() == 1 {
            let wizard = recs
                .model("account.move.send.wizard")
                .with_context(vals! {"active_model": "account.move", "active_ids": active_ids})
                .create(vec![custom_settings])
                .await?;
            wizard
                .call(
                    "action_send_and_print",
                    &[],
                    &vals! {"allow_fallback_pdf": allow_fallback_pdf},
                )
                .await?;
            Ok(Ret::Records(wizard))
        } else {
            let wizard = recs
                .model("account.move.send.batch.wizard")
                .with_context(vals! {"active_model": "account.move", "active_ids": active_ids})
                .create(vec![Object::new()])
                .await?;
            wizard
                .call(
                    "action_send_and_print",
                    &[],
                    &vals! {"force_synchronous": force_synchronous},
                )
                .await?;
            Ok(Ret::Records(wizard))
        }
    }
}

method! {
    /// `_get_invoice_pdf_proforma(self)` (account_move.py:7741): generate the
    /// Proforma of the invoice.
    ///
    /// :return dict: the Proforma's data such as
    /// {'filename': 'INV_2024_0001_proforma.pdf', 'filetype': 'pdf', 'content': ...}
    pub async fn _get_invoice_pdf_proforma(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let filename = call_value(
            recs
                .call("_get_invoice_proforma_pdf_report_filename", &[], &Object::new())
                .await?,
        )
        .to_string();
        // content, report_type = self.env['ir.actions.report']._pre_render_qweb_pdf(
        //     'account.account_invoices', self.ids, data={'proforma': True})
        let rendered = call_value(
            recs
                .model("ir.actions.report")
                .call(
                    "_pre_render_qweb_pdf",
                    &[v!("account.account_invoices"), ids_value(recs)],
                    &vals! {"data": vals! {"proforma": true}},
                )
                .await?,
        );
        let parts = rendered.as_slice().ok_or_else(|| {
            OdooError::internal(
                "_pre_render_qweb_pdf() must return a (content, report_type) pair",
            )
        })?;
        let content = parts.first().cloned().unwrap_or(Value::Null);
        let report_type = parts.get(1).cloned().unwrap_or(Value::Null);
        let content_by_id = call_value(
            recs
                .model("ir.actions.report")
                .call(
                    "_get_splitted_report",
                    &[v!("account.account_invoices"), content, report_type],
                    &Object::new(),
                )
                .await?,
        );
        let content_by_id = content_by_id
            .as_object()
            .ok_or_else(|| OdooError::internal("_get_splitted_report() must return a dict by id"))?;
        // content_by_id[self.id] — the port of `_get_splitted_report` keys the
        // dict by the string form of the record id (a `Value` object key)
        let own_id = recs.int_ids()?.into_iter().next().ok_or_else(|| {
            OdooError::internal("_get_invoice_pdf_proforma() on an empty recordset")
        })?;
        let content = content_by_id
            .get(&own_id.to_string())
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("KeyError: {own_id}")))?;
        let mut result = Object::new();
        result.insert("filename".to_string(), Value::from(filename));
        result.insert("filetype".to_string(), v!("pdf"));
        result.insert("content".to_string(), content);
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_invoice_legal_documents(self, filetype, allow_fallback=False)`
    /// (account_move.py:7756): retrieve the invoice legal document of type
    /// filetype.
    ///
    /// :param filetype: the type of legal document to retrieve. Example: 'pdf'.
    /// :param bool allow_fallback: if True, returns a Proforma if the PDF invoice doesn't exist.
    /// :return dict: the invoice PDF data such as
    /// {'filename': 'INV_2024_0001.pdf', 'filetype': 'pdf', 'content':...}
    /// To extend to add more supported filetypes.
    pub async fn _get_invoice_legal_documents(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let filetype: String = p.get("filetype", "pdf".to_string())?;
        let allow_fallback: bool = p.get("allow_fallback", false)?;
        p.done()?;
        recs.ensure_one()?;
        if filetype == "pdf" {
            let invoice_pdf = recs.recs("invoice_pdf_report_id").await?;
            if !invoice_pdf.is_empty() {
                let mut document = Object::new();
                document.insert("filename".to_string(), invoice_pdf.get("name").await?);
                document.insert("filetype".to_string(), invoice_pdf.get("mimetype").await?);
                document.insert("content".to_string(), invoice_pdf.get("raw").await?);
                return Ok(Ret::Value(v!([document])));
            } else if allow_fallback {
                let proforma = call_value(
                    recs.call("_get_invoice_pdf_proforma", &[], &Object::new()).await?,
                );
                return Ok(Ret::Value(v!([proforma])));
            }
        }
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_get_invoice_legal_documents_all(self, allow_fallback=False)`
    /// (account_move.py:7777): retrieve the invoice legal attachments: PDF,
    /// XML, ...
    ///
    /// :param bool allow_fallback: if True, returns a Proforma if the PDF invoice doesn't exist.
    /// :return list: a list of the attachments data such as
    /// [{'filename': 'INV_2024_0001.pdf', 'filetype': 'pdf', 'content': ...}, ...]
    pub async fn _get_invoice_legal_documents_all(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allow_fallback: bool = p.get("allow_fallback", false)?;
        p.done()?;
        recs.ensure_one()?;
        let invoice_pdf = recs.recs("invoice_pdf_report_id").await?;
        if !invoice_pdf.is_empty() {
            let attachments = call_recs(
                recs
                    .model("account.move.send")
                    .call("_get_invoice_extra_attachments", &[ids_value(recs)], &Object::new())
                    .await?,
                &recs.model("ir.attachment"),
            );
            let mut documents: Vec<Value> = Vec::new();
            for attachment in attachments.iter() {
                let mut document = Object::new();
                document.insert("filename".to_string(), attachment.get("name").await?);
                document.insert("filetype".to_string(), attachment.get("mimetype").await?);
                document.insert("content".to_string(), attachment.get("raw").await?);
                documents.push(Value::Object(document));
            }
            return Ok(Ret::Value(Value::from_vec(documents)));
        } else if allow_fallback {
            let proforma = call_value(
                recs.call("_get_invoice_pdf_proforma", &[], &Object::new()).await?,
            );
            return Ok(Ret::Value(v!([proforma])));
        }
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_message_set_main_attachment_id(self, attachments, force=False, filter_xml=True)`
    /// (account_move.py:7798) — EXTENDS mail mail.thread.main.attachment.
    /// The `attachments` recordset travels as its ids (contract §14).
    pub async fn _message_set_main_attachment_id(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachments_value = p.get("attachments", Value::Null)?;
        let force: bool = p.get("force", false)?;
        let filter_xml: bool = p.get("filter_xml", true)?;
        p.done()?;
        let _ = force; // passed through to super() with the original kwargs
        let attachments = recs.model("ir.attachment").browse(ids_of_value(&attachments_value));
        let mut attachments = attachments;
        if filter_xml {
            attachments = attachments
                .filtered(|att| {
                    Box::pin(async move {
                        // not (att.mimetype == 'text/plain' and
                        //      att.raw.mimetype.endswith('/xml')) — the
                        // `BinaryBytes.mimetype` guess of the raw content
                        let mimetype = att.get("mimetype").await?;
                        if !mimetype.py_eq(&v!("text/plain")) {
                            return Ok(true);
                        }
                        let raw = att.get("raw").await?;
                        let bytes = raw.as_binary().unwrap_or_default().to_vec();
                        let guessed = odoo_tools::mimetypes::guess_mimetype(&bytes, "");
                        Ok(!guessed.ends_with("/xml"))
                    })
                })
                .await?;
        }
        // super()._message_set_main_attachment_id(attachments, force=force,
        //                                         filter_xml=filter_xml)
        cx.call_super(recs, &[ids_value(&attachments)], kwargs).await
    }
}

method! {
    /// `_get_invoice_report_filename(self, extension='pdf', report=None)`
    /// (account_move.py:7805): get the filename of the generated invoice
    /// report with extension file. The `report` recordset travels as its ids
    /// (contract §14).
    pub async fn _get_invoice_report_filename(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let extension: String = p.get("extension", "pdf".to_string())?;
        let report_value = p.opt::<Value>("report")?;
        p.done()?;
        recs.ensure_one()?;
        let mut report = recs_of_value(&report_value.unwrap_or(Value::Bool(false)), &recs.model("ir.actions.report"));
        if report.is_empty() {
            // report = self.partner_id.invoice_template_pdf_report_id
            //          or self.env.ref('account.account_invoices')
            report = recs
                .recs("partner_id")
                .await?
                .recs("invoice_template_pdf_report_id")
                .await?;
            if report.is_empty() {
                report = recs
                    .env()
                    .ref_("account.account_invoices", true)
                    .await?
                    .ok_or_else(|| {
                        OdooError::internal("No record found for unique ID 'account.account_invoices'")
                    })?;
            }
        }
        let print_report_name = report.get("print_report_name").await?;
        if print_report_name.is_truthy() && print_report_name.as_str().is_some() {
            // file_name = safe_eval(report.print_report_name, {'object': self}) —
            // a recordset cannot travel inside the evaluation context
            // (contract §13; needs a record reference marker in safe_eval)
            todo!(
                "TODO(port): account_move.py:7811 safe_eval(report.print_report_name, \
                 {{'object': self}}) needs a record reference marker in safe_eval \
                 (contract §13, unit tools-c)"
            );
        }
        let file_name = recs.get("name").await?.to_string();
        Ok(Ret::Value(Value::from(format!(
            "{}.{extension}",
            file_name.replace('/', "_")
        ))))
    }
}

method! {
    /// `_get_invoice_mail_template_dynamic_report_filename(self, report, extension='pdf')`
    /// (account_move.py:7816): get the filename of the generated invoice
    /// report for a dynamic report. The `report` recordset travels as its ids
    /// (contract §14).
    pub async fn _get_invoice_mail_template_dynamic_report_filename(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let report_value = p.get("report", Value::Null)?;
        let _extension: String = p.get("extension", "pdf".to_string())?; // used after the safe_eval below
        p.done()?;
        recs.ensure_one()?;
        let report = recs_of_value(&report_value, &recs.model("ir.actions.report"));
        let print_report_name = report.get("print_report_name").await?;
        if !print_report_name.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // file_name = safe_eval(report.print_report_name, {'object': self}) —
        // a recordset cannot travel inside the evaluation context
        // (contract §13; needs a record reference marker in safe_eval)
        todo!(
            "TODO(port): account_move.py:7821 safe_eval(report.print_report_name, \
             {{'object': self}}) needs a record reference marker in safe_eval \
             (contract §13, unit tools-c)"
        );
    }
}

method! {
    /// `_get_invoice_proforma_pdf_report_filename(self)` (account_move.py:7824):
    /// get the filename of the generated proforma PDF invoice report.
    pub async fn _get_invoice_proforma_pdf_report_filename(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let display_name = call_value(
            recs.call("_get_move_display_name", &[], &Object::new()).await?,
        )
        .to_string();
        Ok(Ret::Value(Value::from(format!(
            "{}_proforma.pdf",
            display_name.replace(' ', "_").replace('/', "_")
        ))))
    }
}
