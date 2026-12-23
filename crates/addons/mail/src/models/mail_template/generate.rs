//! Port of the value generation of `MailTemplate`
//! (`odoo/addons/mail/models/mail_template.py`, unit mail-mdl-mail_template):
//! the `_generate_template_*` builders and `_generate_template`, the entry
//! point `send_mail_batch` renders a template with.
//!
//! The `render_results` dict travels through the internal calls as a
//! `Value::Object` keyed by the decimal string of the res_ids (a JSON object
//! cannot carry int keys); the cross-unit render primitives
//! (`_render_field`, `_render_lang`, `_classify_per_lang`,
//! `_process_scheduled_date`) keep the same keying — see the status file.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::mail::formataddr;

use super::{db_id, has_method, into_value, rec_ids_value, ret_object, results_entry, ret_value};

method! {
    /// `_generate_template_attachments(self, res_ids, render_fields,
    /// render_results=None)` (mail_template.py:338): Render attachments of
    /// template 'self', returning values for records given by 'res_ids'. Note
    /// that ``report_template_ids`` returns values for 'attachments', as we
    /// have a list of tuple (report_name, binary value) for those reports. It
    /// is considered as being the job of callers to transform those
    /// attachments into valid ``ir.attachment`` records.
    ///
    /// :param list res_ids: list of record IDs on which template is rendered;
    /// :param list render_fields: list of fields to render on template which
    ///   are specific to attachments, e.g. attachment_ids or report_template_ids;
    /// :param dict render_results: res_ids-based dictionary of render values.
    ///   For each res_id, a dict of values based on render_fields is given
    ///
    /// :return: updated (or new) render_results;
    pub(crate) async fn _generate_template_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        let render_fields: Vec<String> = p.get("render_fields", Vec::new())?;
        let render_results: Option<Value> = p.opt("render_results")?;
        p.done()?;
        recs.ensure_one()?;
        let mut results = match render_results {
            Some(value) if value.is_truthy() => {
                value.as_object().cloned().ok_or_else(|| OdooError::internal("render_results must be a dict"))?
            }
            _ => Object::new(),
        };
        generate_template_attachments_impl(recs, &res_ids, &render_fields, &mut results).await?;
        Ok(Ret::Value(Value::Object(results)))
    }
}

/// The body of `_generate_template_attachments` (mail_template.py:338).
pub(crate) async fn generate_template_attachments_impl(
    recs: &Records,
    res_ids: &[i64],
    render_fields: &[String],
    render_results: &mut Object,
) -> OdooResult<()> {
    recs.ensure_one()?;
    // remove empty res_ids
    // Python: `res_ids = list(filter(None, res_ids))`
    let res_ids: Vec<i64> = res_ids.iter().copied().filter(|res_id| *res_id != 0).collect();
    let in_render_fields = |name: &str| render_fields.iter().any(|field| field == name);

    // link template attachments directly
    let attachment_ids = if in_render_fields("attachment_ids") {
        let attachments = recs.recs("attachment_ids").await?;
        Value::from_vec(attachments.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>())
    } else {
        Value::Bool(false)
    };
    // the dynamic reports of the template (their generation below needs the
    // recordset once)
    let report_template_ids = recs.recs("report_template_ids").await?;

    for res_id in &res_ids {
        if in_render_fields("attachment_ids") {
            // Python: `values['attachment_ids'] = self.attachment_ids.ids`
            results_entry(render_results, *res_id)
                .insert("attachment_ids".to_string(), attachment_ids.clone());
        }

        // generate attachments (reports)
        if in_render_fields("report_template_ids") && !report_template_ids.is_empty() {
            for report in report_template_ids.iter() {
                // generate content
                let report_type = report.get("report_type").await?.to_string();
                // Python: `self.env['ir.actions.report']._render_qweb_pdf(report, [res_id])`
                // — the report travels as its id (a recordset cannot cross the
                // `Value` boundary); the result reads as `[content, format]`.
                let (report_content, report_format) = if report_type == "qweb-html" || report_type.starts_with("qweb-pdf") {
                    let ret = ret_value(
                        recs.model("ir.actions.report")
                            .call("_render_qweb_pdf", &[rec_ids_value(&report)?, v!([*res_id])], &Object::new())
                            .await?,
                        "ir.actions.report._render_qweb_pdf",
                    )?;
                    pair_content_format(&ret, "_render_qweb_pdf")?
                } else {
                    let render_res = ret_value(
                        recs.model("ir.actions.report")
                            .call("_render", &[rec_ids_value(&report)?, v!([*res_id])], &Object::new())
                            .await?,
                        "ir.actions.report._render",
                    )?;
                    if !render_res.is_truthy() {
                        return Err(OdooError::user(format!("Unsupported report type {report_type} found.")));
                    }
                    pair_content_format(&render_res, "_render")?
                };
                // Python: `report_content = BinaryBytes(report_content)` — the
                // port keeps the raw bytes (`Value::Binary`).
                // generate name
                let print_report_name = report.get("print_report_name").await?;
                let report_name = if print_report_name.is_truthy() {
                    // Python: `safe_eval(report.print_report_name, {'object': ...browse(res_id), 'time': time})`
                    let model = recs.get("model").await?;
                    let object = recs.env().model(model.as_str().unwrap_or_default()).browse(*res_id);
                    let mut extra = Object::new();
                    extra.insert("time".to_string(), odoo_tools::safe_eval::time_module());
                    odoo_orm::record_snapshot::eval_with_records(
                        print_report_name.as_str().unwrap_or_default(),
                        &[("object", object)],
                        extra,
                    )
                    .await?
                    .to_string()
                } else {
                    // Python: `_('Report')`
                    "Report".to_string()
                };
                let extension = format!(".{report_format}");
                let report_name = if report_name.ends_with(&extension) {
                    report_name
                } else {
                    format!("{report_name}{extension}")
                };
                // Python: `values.setdefault('attachments', []).append((report_name, report_content))`
                let values = results_entry(render_results, *res_id);
                let mut attachments = values
                    .get("attachments")
                    .and_then(Value::as_slice)
                    .map(<[Value]>::to_vec)
                    .unwrap_or_default();
                attachments.push(v!([Value::from(report_name), report_content]));
                values.insert("attachments".to_string(), Value::from_vec(attachments));
            }
        } else if in_render_fields("report_template_ids") {
            // Python: `values['attachments'] = []`
            results_entry(render_results, *res_id).insert("attachments".to_string(), v!([]));
        }
    }

    // hook for attachments-specific computation, used currently only for accounting
    // Python: `hasattr(self.env[self.model], '_process_attachments_for_template_post')`
    let model = recs.get("model").await?;
    if let Some(model) = model.as_str().filter(|model| !model.is_empty()) {
        let target = recs.env().model(model);
        if has_method(&target, "_process_attachments_for_template_post") {
            // Python: `records_attachments = self.env[self.model].browse(res_ids)
            //              ._process_attachments_for_template_post(self)` — the
            // template travels as its ids (a recordset cannot cross the
            // `Value` boundary).
            let records_attachments = ret_object(
                target
                    .browse(res_ids)
                    .call("_process_attachments_for_template_post", &[rec_ids_value(recs)?], &Object::new())
                    .await?,
                "_process_attachments_for_template_post",
            )?;
            for (res_id_key, additional_attachments) in &records_attachments {
                if !additional_attachments.is_truthy() {
                    continue;
                }
                let Ok(res_id) = res_id_key.parse::<i64>() else {
                    return Err(OdooError::internal(
                        "_process_attachments_for_template_post keys must be record ids",
                    ));
                };
                let values = results_entry(render_results, res_id);
                for key in ["attachment_ids", "attachments"] {
                    if let Some(items) = additional_attachments.get(key).filter(|items| items.is_truthy()) {
                        let mut extended = values
                            .get(key)
                            .and_then(Value::as_slice)
                            .map(<[Value]>::to_vec)
                            .unwrap_or_default();
                        extended.extend(items.as_slice().unwrap_or_default().iter().cloned());
                        values.insert(key.to_string(), Value::from_vec(extended));
                    }
                }
            }
        }
    }

    Ok(())
}

/// The `(content, format)` pair a `_render_qweb_pdf` / `_render` dynamic call
/// returns (`[Binary, Str]` over the `Value` boundary).
fn pair_content_format(value: &Value, what: &str) -> OdooResult<(Value, String)> {
    let parts = value
        .as_slice()
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a pair")))?;
    let content = parts.first().cloned().unwrap_or(Value::Bool(false));
    let format = parts
        .get(1)
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a report format")))?
        .to_string();
    Ok((content, format))
}

method! {
    /// `_generate_template_recipients(self, res_ids, render_fields,
    /// allow_suggested=False, find_or_create_partners=False,
    /// render_results=None)` (mail_template.py:411): Render recipients of the
    /// template 'self', returning values for records given by 'res_ids'.
    /// Default values can be generated instead of the template values if
    /// requested by template (see 'use_default_to' field). Email fields
    /// ('email_cc', 'email_to') are transformed into partners if requested
    /// (finding or creating partners). 'partner_to' and 'partner_cc' fields
    /// are respectively transformed into 'partner_ids' and 'partner_cc_ids'
    /// field.
    ///
    /// Note: for performance reason, information from records are transferred
    /// to created partners no matter the company. For example, if we have a
    /// record of company A and one of B with the same email and no related
    /// partner, a partner will be created with company A or B but populated
    /// with information from the 2 records. So some info might be leaked from
    /// one company to the other through the partner.
    ///
    /// :param list res_ids: list of record IDs on which template is rendered;
    /// :param list render_fields: list of fields to render on template which
    ///   are specific to recipients, e.g. email_cc, email_to, partner_cc, partner_to);
    /// :param boolean allow_suggested: when computing default recipients,
    ///   include suggested recipients in addition to minimal defaults;
    /// :param boolean find_or_create_partners: transform emails into partners
    ///   (calling ``find_or_create`` on partner model);
    /// :param dict render_results: res_ids-based dictionary of render values.
    ///   For each res_id, a dict of values based on render_fields is given;
    ///
    /// :return: updated (or new) render_results. It holds 'partner_ids' and
    ///   'partner_cc_ids' keys holding partners given by
    ///   ``_message_get_default_recipients`` and/or generated based on
    ///   'partner_to' and 'partner_cc'. If ``find_or_create_partners`` is
    ///   False emails are present, otherwise they are included as partners
    ///   contained in ``partner_ids`` and ``partner_cc_ids``.
    pub(crate) async fn _generate_template_recipients(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        let render_fields: Vec<String> = p.get("render_fields", Vec::new())?;
        let allow_suggested: bool = p.get("allow_suggested", false)?;
        let find_or_create_partners: bool = p.get("find_or_create_partners", false)?;
        let render_results: Option<Value> = p.opt("render_results")?;
        p.done()?;
        let mut results = match render_results {
            Some(value) if value.is_truthy() => {
                value.as_object().cloned().ok_or_else(|| OdooError::internal("render_results must be a dict"))?
            }
            _ => Object::new(),
        };
        generate_template_recipients_impl(
            recs,
            &res_ids,
            &render_fields,
            allow_suggested,
            find_or_create_partners,
            &mut results,
        )
        .await?;
        Ok(Ret::Value(Value::Object(results)))
    }
}

/// The body of `_generate_template_recipients` (mail_template.py:411).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn generate_template_recipients_impl(
    recs: &Records,
    res_ids: &[i64],
    render_fields: &[String],
    allow_suggested: bool,
    find_or_create_partners: bool,
    render_results: &mut Object,
) -> OdooResult<()> {
    recs.ensure_one()?;
    // Python: `res_ids = list(filter(None, res_ids))`
    let res_ids: Vec<i64> = res_ids.iter().copied().filter(|res_id| *res_id != 0).collect();
    let model = recs.get("model").await?;
    let record_model = recs.env().model(model.as_str().unwrap_or_default());

    // if using default recipients -> ``_message_get_default_recipients`` gives
    // values for email_to, email_cc and partner_ids; if using suggested recipients
    // -> ``_message_get_suggested_recipients_batch`` gives a list of potential
    // recipients (TODO: decide which API to keep)
    let use_default_to = recs.get("use_default_to").await?;
    if use_default_to.is_truthy() && model.is_truthy() {
        if allow_suggested {
            // Python: `Model.browse(res_ids)._message_get_suggested_recipients_batch(
            //     reply_discussion=True, no_create=not find_or_create_partners)` —
            // the result travels as `{str(res_id): [{partner_id, name, email,
            // recipient_type}, ...]}` (a JSON object cannot carry int keys).
            let suggested_recipients = ret_object(
                record_model
                    .browse(res_ids.clone())
                    .call(
                        "_message_get_suggested_recipients_batch",
                        &[],
                        &vals! {"reply_discussion": true, "no_create": !find_or_create_partners},
                    )
                    .await?,
                "_message_get_suggested_recipients_batch",
            )?;
            for (res_id_key, suggested_list) in &suggested_recipients {
                let Ok(res_id) = res_id_key.parse::<i64>() else {
                    return Err(OdooError::internal(
                        "_message_get_suggested_recipients_batch keys must be record ids",
                    ));
                };
                for (recipient_type, field_partner, field_email) in
                    [("to", "partner_ids", "email_to"), ("cc", "partner_cc_ids", "email_cc")]
                {
                    let entries = suggested_list.as_slice().unwrap_or_default();
                    // Python: `pids = [r['partner_id'] for r in suggested_list if r['partner_id']
                    //              if r['recipient_type'] == recipient_type]`
                    let pids: Vec<Value> = entries
                        .iter()
                        .filter(|r| {
                            r.get("recipient_type").and_then(Value::as_str) == Some(recipient_type)
                                && r.get("partner_id").is_some_and(Value::is_truthy)
                        })
                        .map(|r| r.get("partner_id").cloned().unwrap_or(Value::Bool(false)))
                        .collect();
                    // Python: `email_lst = [tools.mail.formataddr((r['name'] or '', r['email'] or ''))
                    //              for r in suggested_list if not r['partner_id']
                    //              and r['recipient_type'] == recipient_type]`
                    let mut email_lst = Vec::new();
                    for r in entries {
                        if r.get("recipient_type").and_then(Value::as_str) != Some(recipient_type)
                            || r.get("partner_id").is_some_and(Value::is_truthy)
                        {
                            continue;
                        }
                        let name = r.get("name").and_then(Value::as_str).unwrap_or_default();
                        let email = r.get("email").and_then(Value::as_str).unwrap_or_default();
                        email_lst.push(formataddr((name, email), "utf-8")?);
                    }
                    let values = results_entry(render_results, res_id);
                    values.insert(field_partner.to_string(), Value::from_vec(pids));
                    values.insert(field_email.to_string(), Value::from(email_lst.join(", ")));
                }
            }
        } else {
            // Python: `default_recipients = Model.browse(res_ids)._message_get_default_recipients()`
            // — `{str(res_id): recipients}` over the `Value` boundary.
            let default_recipients = ret_object(
                record_model
                    .browse(res_ids.clone())
                    .call("_message_get_default_recipients", &[], &Object::new())
                    .await?,
                "_message_get_default_recipients",
            )?;
            for (res_id_key, recipients) in &default_recipients {
                let Ok(res_id) = res_id_key.parse::<i64>() else {
                    return Err(OdooError::internal(
                        "_message_get_default_recipients keys must be record ids",
                    ));
                };
                // Python: `render_results.setdefault(res_id, {}).update(recipients)`
                let values = results_entry(render_results, res_id);
                for (key, value) in recipients.as_object().map(|o| o.iter()).into_iter().flatten() {
                    values.insert(key.clone(), value.clone());
                }
            }
        }
    } else {
        // render fields dynamically which generates recipients
        let recipient_fields = ["email_cc", "email_to", "partner_to", "partner_cc"];
        for field in recipient_fields {
            if !render_fields.iter().any(|render_field| render_field == field) {
                continue;
            }
            // Python: `generated_field_values = self._render_field(field, res_ids)`
            let generated = ret_object(
                recs.call("_render_field", &[Value::from(field), rec_ids_ids_value(&res_ids)?], &Object::new()).await?,
                "_render_field",
            )?;
            for res_id in &res_ids {
                let field_value = generated
                    .get(&super::res_id_key(*res_id))
                    .cloned()
                    .unwrap_or(Value::Bool(false));
                results_entry(render_results, *res_id).insert(field.to_string(), field_value);
            }
        }
    }

    // create partners from emails if asked to
    if find_or_create_partners {
        let mut records_emails: Object = Object::new();
        let mut emails_cc_by_res_id: std::collections::HashMap<i64, Vec<String>> = std::collections::HashMap::new();
        for record in record_model.browse(res_ids.clone()).iter() {
            let record_id = db_id(&record.id()?)?;
            let record_values = results_entry(render_results, record_id);
            // Python: `record_email_cc_lst = tools.email_split(record_values.pop('email_cc', ''))`
            let email_cc_raw = record_values
                .shift_remove("email_cc")
                .unwrap_or(Value::from(""));
            let record_email_cc_lst = odoo_tools::mail::email_split(email_cc_raw.as_str().unwrap_or_default());
            // Python: `record_email_all_lst = tools.email_split(record_values.pop('email_to', ''))
            //              + record_email_cc_lst`
            let email_to_raw = record_values.shift_remove("email_to").unwrap_or(Value::from(""));
            let mut record_email_all_lst = odoo_tools::mail::email_split(email_to_raw.as_str().unwrap_or_default());
            record_email_all_lst.extend(record_email_cc_lst.iter().cloned());
            records_emails.insert(
                super::res_id_key(record_id),
                Value::from_vec(record_email_all_lst.iter().map(|email| Value::from(email.as_str())).collect::<Vec<_>>()),
            );
            // Python: `emails_cc_by_res_id[record.id] = [email_normalize(e) for e in record_email_cc_lst]`
            emails_cc_by_res_id.insert(
                record_id,
                record_email_cc_lst
                    .iter()
                    .map(|email| odoo_tools::mail::email_normalize(email, false).unwrap_or_default())
                    .collect(),
            );
        }
        // Python: `records_partners = Model.browse(res_ids)._partner_find_from_emails(records_emails)`
        // — `{str(res_id): [partner ids]}` over the `Value` boundary.
        let records_partners_value = if has_method(&record_model, "_partner_find_from_emails") {
            record_model
                .browse(res_ids.clone())
                .call("_partner_find_from_emails", &[Value::Object(records_emails.clone())], &Object::new())
                .await?
        } else {
            recs.env()
                .model("mail.thread")
                .call("_partner_find_from_emails", &[Value::Object(records_emails.clone())], &Object::new())
                .await?
        };
        let records_partners = ret_object(records_partners_value, "_partner_find_from_emails")?;
        // Python: `all_partner = list(unique(pid for p in records_partners.values() for pid in p.ids))`
        let mut all_partner: Vec<i64> = Vec::new();
        for partners in records_partners.values() {
            for pid in partners.as_slice().unwrap_or_default() {
                let pid = pid.to_i64().unwrap_or(0);
                if pid != 0 && !all_partner.contains(&pid) {
                    all_partner.push(pid);
                }
            }
        }
        // Python: `partner_by_email = {p.email_normalized: p for p in self.env['res.partner'].browse(all_partner)}`
        let mut partner_by_email: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        for partner in recs.env().model("res.partner").browse(all_partner.clone()).iter() {
            let email_normalized = partner.get("email_normalized").await?;
            if let Some(email) = email_normalized.as_str() {
                if let Some(pid) = partner.id()?.as_i64() {
                    partner_by_email.insert(email.to_string(), pid);
                }
            }
        }
        for (res_id_key, partners) in &records_partners {
            let Ok(res_id) = res_id_key.parse::<i64>() else {
                return Err(OdooError::internal("_partner_find_from_emails keys must be record ids"));
            };
            let record_email_cc_lst = emails_cc_by_res_id
                .get(&res_id)
                .cloned()
                .unwrap_or_default();
            let partner_ids: Vec<i64> = partners
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(|pid| pid.to_i64())
                .collect();
            // Python: `partners_cc_ids = [partner.id for email in record_email_cc_lst
            //              if (partner := partner_by_email.get(email)) in partners]`
            let mut partners_cc_ids: Vec<i64> = Vec::new();
            for email in &record_email_cc_lst {
                if let Some(pid) = partner_by_email.get(email) {
                    if partner_ids.contains(pid) && !partners_cc_ids.contains(pid) {
                        partners_cc_ids.push(*pid);
                    }
                }
            }
            let values = results_entry(render_results, res_id);
            let mut cc_ids = values
                .get("partner_cc_ids")
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            cc_ids.extend(partners_cc_ids.iter().map(|pid| Value::Int(*pid)));
            values.insert("partner_cc_ids".to_string(), Value::from_vec(cc_ids));
            // Python: `render_results[res_id].setdefault('partner_ids', []).extend(
            //     [partner.id for partner in partners if partner.id not in partners_cc_ids_set])`
            let mut to_ids = values
                .get("partner_ids")
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            to_ids.extend(
                partner_ids
                    .iter()
                    .filter(|pid| !partners_cc_ids.contains(pid))
                    .map(|pid| Value::Int(*pid)),
            );
            values.insert("partner_ids".to_string(), Value::from_vec(to_ids));
        }
    }

    // update 'partner_to' and 'partner_cc' rendered values to 'partner_ids' and 'partner_cc_ids'
    // Python: `all_partner = {pid for record_values in render_results.values()
    //              for field in ('partner_to', 'partner_cc')
    //              for pid in self._parse_partner_list_ids(record_values.get(field, ''))}`
    let mut all_partner: Vec<i64> = Vec::new();
    for record_values in render_results.values() {
        for field in ["partner_to", "partner_cc"] {
            let raw = record_values
                .get(field)
                .and_then(Value::as_str)
                .unwrap_or_default();
            for pid in parse_partner_list_ids_impl(raw)? {
                if !all_partner.contains(&pid) {
                    all_partner.push(pid);
                }
            }
        }
    }
    // Python: `existing_pids = set(self.env['res.partner'].sudo().browse(list(all_partner)).exists().ids)`
    let mut existing_pids: Vec<i64> = Vec::new();
    if !all_partner.is_empty() {
        existing_pids = recs
            .env()
            .model("res.partner")
            .sudo(true)
            .browse(all_partner.clone())
            .exists()
            .await?
            .int_ids()?;
    }
    for record_values in render_results.values_mut() {
        let values = record_values
            .as_object_mut()
            .ok_or_else(|| OdooError::internal("render_results entries must be dicts"))?;
        for (src, dst) in [("partner_to", "partner_ids"), ("partner_cc", "partner_cc_ids")] {
            // Python: `partner = record_values.pop(src, '')`
            let partner = values
                .shift_remove(src)
                .unwrap_or(Value::from(""))
                .as_str()
                .unwrap_or_default()
                .to_string();
            if partner.is_empty() {
                continue;
            }
            // Python: `tpl_partner_ids = set(self._parse_partner_list_ids(partner)) & existing_pids`
            let tpl_partner_ids = parse_partner_list_ids_impl(&partner)?;
            let mut extended = values
                .get(dst)
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            for pid in tpl_partner_ids {
                if existing_pids.contains(&pid) && !extended.contains(&Value::Int(pid)) {
                    extended.push(Value::Int(pid));
                }
            }
            values.insert(dst.to_string(), Value::from_vec(extended));
        }
    }

    Ok(())
}

/// The res_ids of a `_render_field` call as the ids value.
fn rec_ids_ids_value(res_ids: &[i64]) -> OdooResult<Value> {
    Ok(Value::from_vec(res_ids.iter().map(|res_id| Value::Int(*res_id)).collect::<Vec<_>>()))
}

/// The body of `_parse_partner_list_ids` (mail_template.py:686-695): the
/// `to_id` local of the Python source.
fn to_id(value: &Value) -> Option<i64> {
    match value {
        Value::Int(id) => Some(*id),
        Value::Float(_) => value.to_i64(),
        Value::Str(text) => {
            let text = text.trim();
            if text.is_empty() {
                return None;
            }
            text.parse::<i64>().ok()
        }
        _ => None,
    }
}

/// The body of `_parse_partner_list_ids` (mail_template.py:677).
pub(crate) fn parse_partner_list_ids_impl(partner_list_ids: &str) -> OdooResult<Vec<i64>> {
    // Python: `try: partner_list_ids = literal_eval(partner_list_ids or '[]')
    //          except (ValueError, SyntaxError): partner_list_ids = partner_list_ids.split(',')`
    let parsed: Vec<Value> = match odoo_tools::safe_eval::const_eval(if partner_list_ids.is_empty() { "[]" } else { partner_list_ids }) {
        Ok(value) => value
            .as_slice()
            .map(<[Value]>::to_vec)
            .unwrap_or_else(|| vec![value]),
        Err(_) => partner_list_ids.split(',').map(|part| Value::from(part.trim())).collect::<Vec<_>>(),
    };
    // Python: `if not isinstance(partner_list_ids, (list, tuple)): partner_list_ids = [partner_list_ids]`
    // (covered by the `as_slice` fallback above) and:
    // `return [pid for pto in partner_list_ids if (pid := to_id(pto))]`
    Ok(parsed.iter().filter_map(to_id).collect())
}

method! {
    /// `_parse_partner_list_ids(cls, partner_list_ids)` (mail_template.py:677),
    /// a classmethod.
    pub(crate) async fn _parse_partner_list_ids(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_list_ids: String = p.get("partner_list_ids", String::new())?;
        p.done()?;
        let _ = _recs;
        Ok(Ret::Value(Value::from_vec(
            parse_partner_list_ids_impl(&partner_list_ids)?.into_iter().map(Value::Int).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_generate_template_scheduled_date(self, res_ids, render_results=None)`
    /// (mail_template.py:533): Render scheduled date based on template 'self'.
    /// Specific parsing is done to ensure value matches ORM expected value:
    /// UTC but without timezone set in value.
    ///
    /// :param list res_ids: list of record IDs on which template is rendered;
    /// :param dict render_results: res_ids-based dictionary of render values.
    ///   For each res_id, a dict of values based on render_fields is given;
    ///
    /// :return: updated (or new) render_results;
    pub(crate) async fn _generate_template_scheduled_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        let render_results: Option<Value> = p.opt("render_results")?;
        p.done()?;
        recs.ensure_one()?;
        let mut results = match render_results {
            Some(value) if value.is_truthy() => {
                value.as_object().cloned().ok_or_else(|| OdooError::internal("render_results must be a dict"))?
            }
            _ => Object::new(),
        };
        generate_template_scheduled_date_impl(recs, &res_ids, &mut results).await?;
        Ok(Ret::Value(Value::Object(results)))
    }
}

/// The body of `_generate_template_scheduled_date` (mail_template.py:533).
pub(crate) async fn generate_template_scheduled_date_impl(
    recs: &Records,
    res_ids: &[i64],
    render_results: &mut Object,
) -> OdooResult<()> {
    recs.ensure_one()?;
    // Python: `scheduled_dates = self._render_field('scheduled_date', res_ids)`
    let scheduled_dates = ret_object(
        recs.call("_render_field", &[v!("scheduled_date"), rec_ids_ids_value(res_ids)?], &Object::new()).await?,
        "_render_field",
    )?;
    for res_id in res_ids {
        // Python: `scheduled_date = self._process_scheduled_date(scheduled_dates.get(res_id))`
        let raw = scheduled_dates.get(&super::res_id_key(*res_id)).cloned().unwrap_or(Value::Bool(false));
        let scheduled_date = into_value(recs.call("_process_scheduled_date", &[raw], &Object::new()).await?);
        // Python: `render_results.setdefault(res_id, {})['scheduled_date'] = scheduled_date`
        results_entry(render_results, *res_id).insert("scheduled_date".to_string(), scheduled_date);
    }
    Ok(())
}

method! {
    /// `_generate_template_static_values(self, res_ids, render_fields,
    /// render_results=None)` (mail_template.py:555): Return values based on
    /// template 'self'. Those are not rendered nor dynamic, just static
    /// values used for configuration of emails.
    ///
    /// :param list res_ids: list of record IDs on which template is rendered;
    /// :param list render_fields: list of fields to render, currently limited
    ///   to a subset (i.e. auto_delete, mail_server_id, model, res_id);
    /// :param dict render_results: res_ids-based dictionary of render values.
    ///   For each res_id, a dict of values based on render_fields is given;
    ///
    /// :return: updated (or new) render_results;
    pub(crate) async fn _generate_template_static_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        let render_fields: Vec<String> = p.get("render_fields", Vec::new())?;
        let render_results: Option<Value> = p.opt("render_results")?;
        p.done()?;
        recs.ensure_one()?;
        let mut results = match render_results {
            Some(value) if value.is_truthy() => {
                value.as_object().cloned().ok_or_else(|| OdooError::internal("render_results must be a dict"))?
            }
            _ => Object::new(),
        };
        generate_template_static_values_impl(recs, &res_ids, &render_fields, &mut results).await?;
        Ok(Ret::Value(Value::Object(results)))
    }
}

/// The body of `_generate_template_static_values` (mail_template.py:555).
pub(crate) async fn generate_template_static_values_impl(
    recs: &Records,
    res_ids: &[i64],
    render_fields: &[String],
    render_results: &mut Object,
) -> OdooResult<()> {
    recs.ensure_one()?;
    let in_render_fields = |name: &str| render_fields.iter().any(|field| field == name);
    for res_id in res_ids {
        // Python: `values = render_results.setdefault(res_id, {})`
        let values = results_entry(render_results, *res_id);

        // technical settings
        if in_render_fields("auto_delete") {
            let auto_delete = recs.get("auto_delete").await?;
            values.insert("auto_delete".to_string(), auto_delete);
        }
        if in_render_fields("email_layout_xmlid") {
            let email_layout_xmlid = recs.get("email_layout_xmlid").await?;
            values.insert("email_layout_xmlid".to_string(), email_layout_xmlid);
        }
        if in_render_fields("mail_server_id") {
            // Python: `values['mail_server_id'] = self.mail_server_id.id`
            let mail_server_id = recs.recs("mail_server_id").await?;
            values.insert("mail_server_id".to_string(), super::id_or_false(&mail_server_id)?);
        }
        if in_render_fields("model") {
            let model = recs.get("model").await?;
            values.insert("model".to_string(), model);
        }
        if in_render_fields("res_id") {
            // Python: `values['res_id'] = res_id or False`
            values.insert(
                "res_id".to_string(),
                if *res_id != 0 { Value::Int(*res_id) } else { Value::Bool(false) },
            );
        }
    }
    Ok(())
}

method! {
    /// `_generate_template(self, res_ids, render_fields,
    /// recipients_allow_suggested=False, find_or_create_partners=False)`
    /// (mail_template.py:588): Render values from template 'self' on records
    /// given by 'res_ids'. Those values are generally used to create a
    /// mail.mail or a mail.message. Model of records is the one defined on
    /// template.
    ///
    /// :param list res_ids: list of record IDs on which template is rendered;
    /// :param list render_fields: list of fields to render on template;
    ///
    /// # recipients generation
    ///
    /// :param boolean recipients_allow_suggested: when computing default
    ///   recipients, include suggested recipients in addition to minimal
    ///   defaults;
    /// :param boolean find_or_create_partners: transform emails into partners
    ///   (see ``_generate_template_recipients``);
    ///
    /// :returns: a dict of (res_ids, values) where values contains all rendered
    ///   fields asked in ``render_fields``. Asking for attachments adds an
    ///   'attachments' key using the format [(report_name, data)] where data
    ///   is a binary value. Asking for recipients adds a 'partner_ids' key.
    ///   Note that 2many fields contain a list of IDs, not commands.
    pub(crate) async fn _generate_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Vec<i64> = p.get("res_ids", Vec::new())?;
        let render_fields: Vec<String> = p.get("render_fields", Vec::new())?;
        let recipients_allow_suggested: bool = p.get("recipients_allow_suggested", false)?;
        let find_or_create_partners: bool = p.get("find_or_create_partners", false)?;
        p.done()?;
        let mut render_results = Object::new();
        generate_template_impl(
            recs,
            &res_ids,
            &render_fields,
            recipients_allow_suggested,
            find_or_create_partners,
            &mut render_results,
        )
        .await?;
        Ok(Ret::Value(Value::Object(render_results)))
    }
}

/// The body of `_generate_template` (mail_template.py:588).
pub(crate) async fn generate_template_impl(
    recs: &Records,
    res_ids: &[i64],
    render_fields: &[String],
    recipients_allow_suggested: bool,
    find_or_create_partners: bool,
    render_results: &mut Object,
) -> OdooResult<()> {
    recs.ensure_one()?;
    let render_fields_set: HashSet<&str> = render_fields.iter().map(String::as_str).collect();
    let fields_specific: HashSet<&str> = HashSet::from([
        "attachment_ids",      // attachments
        "email_cc",            // recipients
        "email_to",            // recipients
        "partner_to",          // recipients
        "partner_cc",          // recipients
        "report_template_ids", // attachments
        "scheduled_date",      // specific
        // not rendered (static)
        "auto_delete",
        "email_layout_xmlid",
        "mail_server_id",
        "model",
        "res_id",
    ]);

    // Python: `for (template, template_res_ids) in self._classify_per_lang(res_ids).values():`
    // — the classification travels as `{lang: [template_ids, res_ids]}` over
    // the `Value` boundary; the port re-browses the template ids and restores
    // the lang context (the classification key), see the status file.
    let classified = ret_object(
        recs.call("_classify_per_lang", &[rec_ids_ids_value(res_ids)?], &Object::new()).await?,
        "_classify_per_lang",
    )?;
    for (lang, pair) in &classified {
        let parts = pair
            .as_slice()
            .ok_or_else(|| OdooError::internal("_classify_per_lang entries must be [template_ids, res_ids] pairs"))?;
        let template_ids =
            super::ids_of_value(&parts.first().cloned().unwrap_or(Value::Bool(false)));
        let template_res_ids: Vec<i64> = parts
            .get(1)
            .cloned()
            .unwrap_or(Value::Bool(false))
            .to_ids()
            .unwrap_or_default();
        let template = recs.browse(template_ids).with_context(vals! {"lang": lang.as_str()});

        // render fields not rendered by sub methods
        // Python: `fields_torender = {field for field in render_fields_set if field not in fields_specific}`
        let mut fields_torender: Vec<&str> = render_fields_set
            .iter()
            .copied()
            .filter(|field| !fields_specific.contains(field))
            .collect();
        fields_torender.sort_unstable();
        for field in fields_torender {
            // Python: `generated_field_values = template._render_field(field, template_res_ids)`
            let generated = ret_object(
                template.call("_render_field", &[Value::from(field), rec_ids_ids_value(&template_res_ids)?], &Object::new()).await?,
                "_render_field",
            )?;
            for (res_id_key, field_value) in &generated {
                let Ok(res_id) = res_id_key.parse::<i64>() else {
                    return Err(OdooError::internal("_render_field keys must be record ids"));
                };
                // Python: `render_results.setdefault(res_id, {})[field] = field_value`
                results_entry(render_results, res_id).insert(field.to_string(), field_value.clone());
            }
        }

        // render recipients
        let recipient_fields = ["email_cc", "email_to", "partner_to", "partner_cc"];
        if recipient_fields.iter().any(|field| render_fields_set.contains(field)) {
            generate_template_recipients_impl(
                &template,
                &template_res_ids,
                render_fields,
                recipients_allow_suggested,
                find_or_create_partners,
                render_results,
            )
            .await?;
        }

        // render scheduled_date
        if render_fields_set.contains("scheduled_date") {
            generate_template_scheduled_date_impl(&template, &template_res_ids, render_results).await?;
        }

        // add values static for all res_ids
        generate_template_static_values_impl(&template, &template_res_ids, render_fields, render_results).await?;

        // generate attachments if requested
        if render_fields_set.contains("attachment_ids") || render_fields_set.contains("report_template_ids") {
            generate_template_attachments_impl(&template, &template_res_ids, render_fields, render_results).await?;
        }
    }

    Ok(())
}
