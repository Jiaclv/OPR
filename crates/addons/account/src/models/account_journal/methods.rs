//! Port of the reporting, document and notification methods of
//! `AccountJournal` (`odoo/addons/account/models/account_journal.py` lines
//! 1132-1424).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::mail::{email_normalize, email_normalize_all};
use odoo_tools::misc::hash::hash_sign;
use odoo_tools::urls::urljoin;

use super::{ids_of_value, into_value, into_recs, rec_ids_value_of, urlencode};
use super::compute::normalized_email_set;

method! {
    /// `action_configure_bank_journal(self)` (account_journal.py:1132): this
    /// function is called by the "configure" button of bank journals, visible
    /// on dashboard if no bank statement source has been defined yet.
    pub async fn action_configure_bank_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // We simply call the setup bar function.
        let self_id = recs.id().ok().map(|id| id.to_value()).unwrap_or(Value::Bool(false));
        Ok(recs
            .model("res.company")
            .with_context(vals! {"default_linked_journal_id": self_id})
            .call("setting_init_bank_account_action", &[], &Object::new())
            .await?)
    }
}

method! {
    /// `_create_document_from_attachment(self, attachment_ids)` (account_journal.py:1139):
    /// create the invoices from files.
    pub async fn _create_document_from_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachment_ids: Value = p.get("attachment_ids", Value::Bool(false))?;
        p.done()?;
        let mut self_recs = recs.clone();
        let mut journal_type = Value::Bool(false);
        if self_recs.is_empty() {
            let default_journal_id = recs
                .env()
                .context()
                .get("default_journal_id")
                .cloned()
                .unwrap_or(Value::Bool(false));
            self_recs = recs.model("account.journal").browse(ids_of_value(&default_journal_id));
        }
        let move_type = recs
            .env()
            .context()
            .get("default_move_type")
            .cloned()
            .unwrap_or_else(|| v!("entry"));
        if self_recs.is_empty() {
            let sale_types = into_value(
                recs
                    .model("account.move")
                    .call("get_sale_types", &[v!(true)], &Object::new())
                    .await?,
            );
            let purchase_types = into_value(
                recs
                    .model("account.move")
                    .call("get_purchase_types", &[v!(true)], &Object::new())
                    .await?,
            );
            let in_sale = sale_types
                .as_slice()
                .map(|types| types.iter().any(|t| t.py_eq(&move_type)))
                .unwrap_or(false);
            let in_purchase = purchase_types
                .as_slice()
                .map(|types| types.iter().any(|t| t.py_eq(&move_type)))
                .unwrap_or(false);
            if in_sale {
                journal_type = v!("sale");
            } else if in_purchase {
                journal_type = v!("purchase");
            } else {
                return Err(OdooError::user(
                    "The journal in which to upload the invoice is not specified. ",
                ));
            }
            let company = recs.env().company().await?;
            let company_domain = into_value(
                recs
                    .model("account.journal")
                    .call("_check_company_domain", &[rec_ids_value_of(&company)?], &Object::new())
                    .await?,
            );
            let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            domain_items.push(v!(["type", "=", journal_type.clone()]));
            self_recs = recs
                .model("account.journal")
                .search(&Value::from_vec(domain_items), 0, Some(1), None)
                .await?;
        }

        let attachments = recs.model("ir.attachment").browse(ids_of_value(&attachment_ids));
        if attachments.is_empty() {
            return Err(OdooError::user("No attachment was provided"));
        }

        if self_recs.is_empty() {
            let company = recs.env().company().await?;
            let display_name = if company.is_empty() {
                Value::Bool(false)
            } else {
                company.get("display_name").await?
            };
            let message = into_value(
                recs
                    .model("account.journal")
                    .call(
                        "_build_no_journal_error_msg",
                        &[display_name, v!([journal_type.clone()])],
                        &Object::new(),
                    )
                    .await?,
            );
            return Err(OdooError::user(message.to_string()));
        }

        // Create one invoice per group.
        let self_id = self_recs.id().ok().map(|id| id.to_value()).unwrap_or(Value::Bool(false));
        let author_partner = recs.env().user().recs("partner_id").await?;
        let invoices = into_recs(
            recs
                .model("account.move")
                .with_context(vals! {
                    "default_journal_id": self_id,
                    "skip_is_manually_modified": true,
                    "einvoice_notification_author_id": rec_ids_value_of(&author_partner)?,
                })
                .call("_create_records_from_attachments", &[rec_ids_value_of(&attachments)?], &Object::new())
                .await?,
            &recs.model("account.move"),
        )?;

        for invoice in invoices.iter() {
            invoice.call("_autopost_bill", &[], &Object::new()).await?;
        }

        Ok(Ret::Records(invoices))
    }
}

method! {
    /// `create_document_from_attachment(self, attachment_ids)` (account_journal.py:1177):
    /// create the invoices from files. :return: A action redirecting to
    /// account.move list/form view.
    pub async fn create_document_from_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachment_ids: Value = p.get("attachment_ids", Value::Bool(false))?;
        p.done()?;
        let invoices = into_recs(
            recs.call("_create_document_from_attachment", &[attachment_ids], &Object::new()).await?,
            recs,
        )?;
        let mut action_vals = vals! {
            "name": "Generated Documents",
            "domain": v!([v!(["id", "in", rec_ids_value_of(&invoices)?])]),
            "res_model": "account.move",
            "type": "ir.actions.act_window",
            "context": Value::Object(recs.env().context().clone()),
        };
        if invoices.len() == 1 {
            let res_id = invoices.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false));
            action_vals.insert("views".into(), v!([v!([false, "form"])]));
            action_vals.insert("view_mode".into(), v!("form"));
            action_vals.insert("res_id".into(), res_id);
        } else {
            action_vals.insert("views".into(), v!([v!([false, "list"]), v!([false, "kanban"]), v!([false, "form"])]));
            action_vals.insert("view_mode".into(), v!("list, kanban, form"));
        }
        Ok(Ret::Value(Value::Object(action_vals)))
    }
}

method! {
    /// `_get_journal_bank_account_balance(self, domain=None)` (account_journal.py:1207):
    /// get the bank balance of the current journal by filtering the journal
    /// items using the journal's accounts.
    ///
    /// /!\ The current journal is not part of the applied domain. This is the
    /// expected behavior since we only want a logic based on accounts.
    ///
    /// :param domain:  An additional domain to be applied on the account.move.line model.
    /// :return:        Tuple having balance expressed in journal's currency
    ///                 along with the total number of move lines having the same
    ///                 account as of the journal's default account.
    pub async fn _get_journal_bank_account_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Option<Value> = p.opt("domain")?;
        p.done()?;
        recs.ensure_one()?;
        let default_account = recs.recs("default_account_id").await?;
        let account_ids = Value::Tuple(default_account.ids().iter().map(Id::to_value).collect::<Vec<Value>>());
        let mut domain_items = vec![
            v!(["account_id", "in", account_ids]),
            v!(["display_type", "not in", v!(["line_section", "line_subsection", "line_note"])]),
            v!(["parent_state", "!=", "cancel"]),
        ];
        if let Some(extra) = domain.as_ref().filter(|domain| domain.is_truthy()) {
            if let Some(extra) = extra.as_slice() {
                domain_items.extend(extra.iter().cloned());
            }
        }
        let rows = recs
            .model("account.move.line")
            ._read_group(
                &Value::from_vec(domain_items),
                &[],
                &[
                    "__count".to_string(),
                    "balance:sum".to_string(),
                    "amount_currency:sum".to_string(),
                ],
                &[],
                0,
                None,
                None,
            )
            .await?;
        // nb_lines, balance, amount_currency = ...[0]
        let row = rows.first().and_then(Value::as_slice).map(<[Value]>::to_vec).unwrap_or_default();
        let nb_lines = row.first().cloned().unwrap_or(Value::Int(0));
        let balance = row.get(1).cloned().unwrap_or(Value::Int(0));
        let amount_currency = row.get(2).cloned().unwrap_or(Value::Int(0));

        let company = recs.recs("company_id").await?;
        let company_currency = if company.is_empty() {
            Value::Bool(false)
        } else {
            company.get("currency_id").await?
        };
        let currency_id = recs.get("currency_id").await?;
        let journal_currency = if currency_id.is_truthy() && currency_id != company_currency {
            currency_id
        } else {
            Value::Bool(false)
        };
        Ok(Ret::Value(Value::Tuple(vec![
            if journal_currency.is_truthy() { amount_currency } else { balance },
            nb_lines,
        ])))
    }
}

method! {
    /// `_get_journal_inbound_outstanding_payment_accounts(self)` (account_journal.py:1231):
    /// :return: A recordset with all the account.account used by this journal
    /// for inbound transactions.
    pub async fn _get_journal_inbound_outstanding_payment_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Records(
            recs.recs("inbound_payment_method_line_ids")
                .await?
                .recs("payment_account_id")
                .await?,
        ))
    }
}

method! {
    /// `_get_journal_outbound_outstanding_payment_accounts(self)` (account_journal.py:1238):
    /// :return: A recordset with all the account.account used by this journal
    /// for outbound transactions.
    pub async fn _get_journal_outbound_outstanding_payment_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Records(
            recs.recs("outbound_payment_method_line_ids")
                .await?
                .recs("payment_account_id")
                .await?,
        ))
    }
}

method! {
    /// `_process_reference_for_sale_order(self, order_reference)` (account_journal.py:1272):
    /// returns the order reference to be used for the payment.
    /// Hook to be overriden: see l10n_ch for an example.
    pub async fn _process_reference_for_sale_order(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let order_reference: Value = p.get("order_reference", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(order_reference))
    }
}

method! {
    /// `_get_journal_notification_unsubscribe_scope(self)` (account_journal.py:1284).
    pub async fn _get_journal_notification_unsubscribe_scope(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!("account_journal_notification_unsubscribe")))
    }
}

method! {
    /// `_unsubscribe_invoice_notification_email(self, email_to_remove)` (account_journal.py:1287).
    pub async fn _unsubscribe_invoice_notification_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_to_remove: String = p.get("email_to_remove", String::new())?;
        p.done()?;
        recs.ensure_one()?;
        let normalized_to_remove = email_normalize(&email_to_remove, false);
        let incoming = recs.get("incoming_einvoice_notification_email").await?;
        let incoming = if incoming.is_truthy() { incoming.to_string() } else { String::new() };
        let subscribed_emails = normalized_email_set(&incoming);
        let Some(normalized_to_remove) = normalized_to_remove else {
            return Ok(Ret::Value(Value::Bool(false)));
        };
        if !subscribed_emails.contains(&normalized_to_remove) {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let mut remaining = subscribed_emails;
        remaining.remove(&normalized_to_remove);
        recs.set(
            "incoming_einvoice_notification_email",
            Value::from(remaining.iter().cloned().collect::<Vec<_>>().join(", ")),
        )
        .await?;
        Ok(Ret::Value(Value::Bool(true)))
    }
}

method! {
    /// `_notify_einvoices_received(self, moves)` (account_journal.py:1297).
    pub async fn _notify_einvoices_received(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_value: Value = p.get("moves", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let moves = recs.model("account.move").browse(ids_of_value(&moves_value));
        // legacy if module was not upgraded
        let new_mail_template = recs
            .env()
            .ref_("account.mail_template_invoice_subscriber", false)
            .await?;
        if new_mail_template.is_some() {
            // if module was upgraded, this is handled in _notify_invoice_subscribers
            return Ok(Ret::None);
        }

        let incoming = recs.get("incoming_einvoice_notification_email").await?;
        let incoming = if incoming.is_truthy() { incoming.to_string() } else { String::new() };
        let emails = normalized_email_set(&incoming);
        if moves.is_empty() || emails.is_empty() {
            return Ok(Ret::None);
        }

        let mail_template = recs
            .env()
            .ref_("account.mail_template_einvoice_notification", false)
            .await?;
        let Some(mail_template) = mail_template else {
            return Ok(Ret::None);
        };

        mail_template
            .with_context(vals! {"einvoices": rec_ids_value_of(&moves)?})
            .call("send_mail", &[recs.id()?.to_value()], &vals! {"force_send": true})
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `button_unsubscribe_from_invoice_notifications(self)` (account_journal.py:1314):
    /// deprecated, to remove in master.
    pub async fn button_unsubscribe_from_invoice_notifications(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        recs.set("incoming_einvoice_notification_email", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_notify_invoice_subscribers(self, invoice, mail_params=None)` (account_journal.py:1319).
    pub async fn _notify_invoice_subscribers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let invoice_value: Value = p.get("invoice", Value::Bool(false))?;
        let mail_params: Option<Object> = p.opt("mail_params")?;
        p.done()?;
        recs.ensure_one()?;
        let invoice = recs.model("account.move").browse(ids_of_value(&invoice_value));
        invoice.ensure_one()?;

        let incoming = recs.get("incoming_einvoice_notification_email").await?;
        let incoming = if incoming.is_truthy() { incoming.to_string() } else { String::new() };
        let mut recipients = normalized_email_set(&incoming);
        if recipients.is_empty() {
            return Ok(Ret::None);
        }

        let author_id = recs
            .env()
            .context()
            .get("einvoice_notification_author_id")
            .cloned()
            .unwrap_or(Value::Bool(false));
        let author = recs.model("res.partner").browse(ids_of_value(&author_id));
        let invoice_user_partner = invoice.recs("invoice_user_id").await?.recs("partner_id").await?;
        let partners = author.union_one(&invoice_user_partner)?;
        for partner in partners.iter() {
            let email = partner.get("email").await?;
            let email = if email.is_truthy() { email.to_string() } else { String::new() };
            for email in email_normalize_all(&email) {
                recipients.remove(&email);
            }
        }

        if recipients.is_empty() {
            return Ok(Ret::None);
        }

        let template = recs
            .env()
            .ref_("account.mail_template_invoice_subscriber", false)
            .await?;
        let Some(template) = template else {
            // we add the template in stable, thus this might happen if the module was not upgraded
            recs.call("_notify_einvoices_received", &[invoice_value], &Object::new()).await?;
            return Ok(Ret::None);
        };

        // `self.get_base_url()`
        let base_url = into_value(recs.call("get_base_url", &[], &Object::new()).await?).to_string();
        let scope = into_value(
            recs
                .call("_get_journal_notification_unsubscribe_scope", &[], &Object::new())
                .await?,
        )
        .to_string();
        // `hash_sign(self.sudo().env, scope=...)`: the secret is the
        // `database.secret` config parameter (misc.hash.hash_sign)
        let secret = into_value(
            recs
                .sudo(true)
                .model("ir.config_parameter")
                .call("get_param", &[v!("database.secret")], &Object::new())
                .await?,
        )
        .to_string();
        let self_id = recs.id()?.to_value();
        for recipient in recipients.iter() {
            let unsubscribe_token = hash_sign(
                &scope,
                &v!({
                    "email_to_unsubscribe": recipient.clone(),
                    "journal_id": self_id.clone(),
                }),
                None,
                None,
                secret.as_bytes(),
            )?;
            let unsubscribe_url = urljoin(
                &base_url,
                &format!("/my/journal/{}/unsubscribe?{}", self_id.to_string(), urlencode(&[("token", &unsubscribe_token)])),
            )?;
            let mut email_values = mail_params.clone().unwrap_or_default();
            email_values.insert("email_to".into(), Value::from(recipient.as_str()));
            template
                .with_context(vals! {"unsubscribe_url": unsubscribe_url})
                .call("send_mail", &[invoice.id()?.to_value()], &vals! {
                    "email_values": Value::Object(email_values),
                    "force_send": true,
                })
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `button_fetch_in_einvoices(self)` (account_journal.py:1357). TO OVERRIDE:
    /// abstract method to fetch e-invoices. Should fetch vendor bill invoices
    /// synchronously and doesn't return anything.
    pub async fn button_fetch_in_einvoices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `button_refresh_out_einvoices_status(self)` (account_journal.py:1365). TO
    /// OVERRIDE: abstract method to fetch e-invoice statuses. Should fetch
    /// customer invoices statuses synchronously and doesn't return anything.
    pub async fn button_refresh_out_einvoices_status(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `message_new(self, msg_dict, custom_values=None)` (account_journal.py:1373),
    /// `@api.model`.
    pub async fn message_new(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut msg_dict: Object = p.get("msg_dict", Object::new())?;
        let custom_values: Object = p.get("custom_values", Object::new())?;
        p.done()?;

        let journal_id = match custom_values.get("journal_id").filter(|v| v.is_truthy()) {
            Some(journal_id) => journal_id.clone(),
            None => recs
                .env()
                .context()
                .get("default_journal_id")
                .cloned()
                .unwrap_or(Value::Bool(false)),
        };
        let journal = recs.model("account.journal").browse(ids_of_value(&journal_id));

        let journal_type = if journal.is_empty() {
            Value::Bool(false)
        } else {
            journal.get("type").await?
        };
        let is_bank_cash_credit =
            journal_type == v!("bank") || journal_type == v!("cash") || journal_type == v!("credit");
        if !is_bank_cash_credit {
            // `super().message_new(msg_dict, custom_values=custom_values)`
            let mut super_kwargs = kwargs.clone();
            super_kwargs.insert("msg_dict".into(), Value::Object(msg_dict.clone()));
            super_kwargs.insert("custom_values".into(), Value::Object(custom_values.clone()));
            return cx.call_super(recs, &[], &super_kwargs).await;
        }

        // `attachments_raw = msg_dict.pop('attachments', [])`
        let attachments_raw = msg_dict
            .shift_remove("attachments")
            .unwrap_or_else(|| v!([]));
        let mut attachment_vals_list: Vec<Value> = Vec::new();
        for attachment in attachments_raw.as_slice().unwrap_or(&[]) {
            // `attachment.content` / `attachment.fname` — the mail thread passes
            // attachment objects; the port reads them as dicts
            let content = attachment.get("content").cloned().unwrap_or(Value::Bool(false));
            let content_encoded: Vec<u8> = match &content {
                Value::Str(s) => s.as_bytes().to_vec(),
                Value::Binary(b) => b.clone(),
                _ => Vec::new(),
            };
            let fname = attachment.get("fname").cloned().unwrap_or(Value::Bool(false));
            attachment_vals_list.push(v!({
                "name": fname,
                "raw": content_encoded,
            }));
        }

        let attachments = into_recs(
            recs
                .model("ir.attachment")
                .call("create", &[Value::from_vec(attachment_vals_list)], &Object::new())
                .await?,
            &recs.model("ir.attachment"),
        )?;

        if !attachments.is_empty() {
            msg_dict.insert(
                "attachment_ids".into(),
                Value::from_vec(attachments.ids().iter().map(Id::to_value).collect::<Vec<Value>>()),
            );

            let statement_domain = into_value(
                journal
                    .with_context(odoo_orm::records::ContextReplace(odoo_tools::misc::clean_context(
                        recs.env().context(),
                    )))
                    .call("_import_bank_statement", &[rec_ids_value_of(&attachments)?], &Object::new())
                    .await?,
            );
            let statement_domain = statement_domain
                .get("domain")
                .cloned()
                .unwrap_or_else(|| v!([v!([0, "=", 1])])); // [Domain.FALSE]
            let records = recs
                .model("account.bank.statement.line")
                .search(&statement_domain, 0, None, None)
                .await?;

            if !records.is_empty() {
                let safe_post_values = vals! {
                    "body": msg_dict.get("body").cloned().unwrap_or_else(|| v!("")),
                    "subject": msg_dict.get("subject").cloned().unwrap_or_else(|| v!("")),
                    "author_id": msg_dict.get("author_id").cloned().unwrap_or(Value::Bool(false)),
                    "email_from": msg_dict.get("email_from").cloned().unwrap_or(Value::Bool(false)),
                    "message_type": msg_dict.get("message_type").cloned().unwrap_or_else(|| v!("email")),
                    "attachment_ids": msg_dict
                        .get("attachment_ids")
                        .cloned()
                        .unwrap_or_else(|| v!([])),
                    "subtype_xmlid": "mail.mt_note",
                };

                for record in records.slice(1, None).iter() {
                    record.call("message_post", &[], &safe_post_values).await?;
                }

                return Ok(Ret::Records(records.slice(0, Some(1))));
            }
        }

        let mut super_kwargs = kwargs.clone();
        super_kwargs.insert("msg_dict".into(), Value::Object(msg_dict));
        super_kwargs.insert("custom_values".into(), Value::Object(custom_values));
        cx.call_super(recs, &[], &super_kwargs).await
    }
}
