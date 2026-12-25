//! The HOOKS block of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 8274-8501): the
//! ready-to-send hooks, the reversal entry, the print/export helpers and the
//! misc tooling of this range.

use std::collections::HashSet;
use std::future::Future;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SQL, SqlArg};

use super::helpers::{call_recs, call_value, ids_of_value, ids_value, is_purchase_document};

method! {
    /// `_action_invoice_ready_to_be_sent(self)` (account_move.py:8278): hook
    /// allowing custom code when an invoice becomes ready to be sent by mail
    /// to the customer. For example, when an EDI document must be sent to the
    /// government and be signed by it.
    pub async fn _action_invoice_ready_to_be_sent(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_is_ready_to_be_sent(self)` (account_move.py:8283): helper telling if
    /// a journal entry is ready to be sent by mail to the customer.
    ///
    /// :return: True if the invoice is ready, False otherwise.
    pub async fn _is_ready_to_be_sent(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(Value::Bool(true)))
    }
}

method! {
    /// `_can_force_cancel(self)` (account_move.py:8291): hook to indicate
    /// whether it should be possible to force-cancel this invoice, that is,
    /// cancel it without waiting for the cancellation request to succeed.
    pub async fn _can_force_cancel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_send_only_when_ready(self)` — `@contextmanager` (account_move.py:8298).
    ///
    /// The `with` body cannot travel through the calling convention
    /// (contract §13); the logic is ported as [`send_only_when_ready`], which
    /// takes the body as a closure — the registered form is a `todo!` (see
    /// the status file).
    pub async fn _send_only_when_ready(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        todo!(
            "TODO(port): account_move.py:8298 the @contextmanager body cannot travel \
             through a dynamic call (contract §13); use the free function \
             send_only_when_ready(.., body)"
        );
    }
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The body of `_send_only_when_ready` (account_move.py:8298): run ``body``
/// and, when a move that was not ready became ready inside it, run
/// `_action_invoice_ready_to_be_sent` on those.
pub async fn send_only_when_ready<F, Fut, T>(recs: &Records, body: F) -> OdooResult<T>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = OdooResult<T>>,
{
    // moves_not_ready = self.filtered(lambda x: not x._is_ready_to_be_sent())
    let moves_not_ready = recs
        .filtered(|move_| {
            Box::pin(async move {
                let ready = call_value(
                    move_.call("_is_ready_to_be_sent", &[], &Object::new()).await?,
                );
                Ok(!ready.is_truthy())
            })
        })
        .await?;

    let result = body().await;

    // finally: moves_now_ready = moves_not_ready.filtered(...)
    let moves_now_ready = moves_not_ready
        .filtered(|move_| {
            Box::pin(async move {
                let ready = call_value(
                    move_.call("_is_ready_to_be_sent", &[], &Object::new()).await?,
                );
                Ok(ready.is_truthy())
            })
        })
        .await?;
    if !moves_now_ready.is_empty() {
        moves_now_ready
            .call("_action_invoice_ready_to_be_sent", &[], &Object::new())
            .await?;
    }
    result
}

method! {
    /// `_invoice_paid_hook(self)` (account_move.py:8309): hook to be
    /// overrided called when the invoice moves to the paid state.
    pub async fn _invoice_paid_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_lines_onchange_currency(self)` (account_move.py:8312): override
    /// needed for COGS.
    pub async fn _get_lines_onchange_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(recs.recs("line_ids").await?))
    }
}

method! {
    /// `_get_invoice_in_payment_state(self)` — `@api.model` (account_move.py:8316):
    /// hook to give the state when the invoice becomes fully paid. This is
    /// necessary because the users working with only invoicing don't want to
    /// see the 'in_payment' state. Then, this method will be overridden in
    /// the accountant module to enable the 'in_payment' state.
    pub async fn _get_invoice_in_payment_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!("paid")))
    }
}

method! {
    /// `_get_name_invoice_report(self)` (account_move.py:8323): this method
    /// need to be inherit by the localizations if they want to print a
    /// custom invoice report instead of the default one. For example please
    /// review the l10n_ar module.
    pub async fn _get_name_invoice_report(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!("account.report_invoice_document")))
    }
}

method! {
    /// `_is_downpayment(self)` (account_move.py:8329): return true if the
    /// invoice is a downpayment. Down-payments can be created from a sale
    /// order. This method is overridden in the sale order module.
    pub async fn _is_downpayment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_refunds_origin_required(self)` (account_move.py:8335).
    pub async fn _refunds_origin_required(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_set_reversed_entry(self, credit_note)` (account_move.py:8338): try
    /// to find the original invoice for a single credit_note. The
    /// `credit_note` recordset travels as its ids (contract §14).
    pub async fn _set_reversed_entry(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let credit_note_value = p.get("credit_note", Value::Null)?;
        p.done()?;
        let credit_note = recs.model("account.move").browse(ids_of_value(&credit_note_value));
        if credit_note.len() != 1 || credit_note.get("move_type").await? != v!("out_refund") {
            return Ok(Ret::None);
        }

        // original_invoice = self.filtered(lambda inv: inv.move_type == 'out_invoice'
        //     and credit_note.invoice_line_ids.sale_line_ids <= inv.invoice_line_ids.sale_line_ids)
        let credit_note_sale_line_ids: HashSet<Id> = credit_note
            .recs("invoice_line_ids")
            .await?
            .recs("sale_line_ids")
            .await?
            .ids()
            .to_vec()
            .into_iter()
            .collect();
        let original_invoice = recs
            .filtered(|inv| {
                let credit_note_sale_line_ids = credit_note_sale_line_ids.clone();
                Box::pin(async move {
                    if inv.get("move_type").await? != v!("out_invoice") {
                        return Ok(false);
                    }
                    let inv_sale_line_ids: HashSet<Id> = inv
                        .recs("invoice_line_ids")
                        .await?
                        .recs("sale_line_ids")
                        .await?
                        .ids()
                        .to_vec()
                        .into_iter()
                        .collect();
                    // credit_note.sale_line_ids <= inv.sale_line_ids (subset)
                    Ok(credit_note_sale_line_ids.is_subset(&inv_sale_line_ids))
                })
            })
            .await?;
        if original_invoice.len() == 1 {
            let refunds_origin_required = call_value(
                original_invoice
                    .call("_refunds_origin_required", &[], &Object::new())
                    .await?,
            );
            if refunds_origin_required.is_truthy() {
                // credit_note.reversed_entry_id = original_invoice.id
                credit_note
                    .set("reversed_entry_id", original_invoice.ids()[0].to_value())
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `get_invoice_localisation_fields_required_to_invoice(self, country_id)`
    /// — `@api.model` (account_move.py:8348): returns the list of fields that
    /// needs to be filled when creating an invoice for the selected country.
    ///
    /// :param country_id: The country for which we want the fields.
    /// :return: an array of ir.model.fields for which the user should provide values.
    pub async fn get_invoice_localisation_fields_required_to_invoice(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let _country_id = p.opt::<Value>("country_id")?;
        p.done()?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `get_extra_print_items(self)` (account_move.py:8360): helper to
    /// dynamically add items in the 'Print' menu of list and form of
    /// account.move.
    pub async fn get_extra_print_items(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_get_move_zip_export_docs(self, allow_fallback=True)`
    /// (account_move.py:8365): the documents the move zip export carries.
    pub async fn _get_move_zip_export_docs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allow_fallback: bool = p.get("allow_fallback", true)?;
        p.done()?;
        recs.ensure_one()?;
        // allow_fallback = allow_fallback and self.state == 'posted'
        let allow_fallback = allow_fallback && recs.get("state").await?.py_eq(&v!("posted"));

        if is_purchase_document(recs, true).await? {
            let attachments = call_recs(
                recs
                    .model("account.move.send")
                    .call("_get_invoice_extra_attachments", &[ids_value(recs)], &Object::new())
                    .await?,
                &recs.model("ir.attachment"),
            );
            let main = recs.recs("message_main_attachment_id").await?;
            let mut attachments = attachments;
            // if main and main not in attachments: attachments = main | attachments
            if !main.is_empty() && !attachments.contains(&main)? {
                attachments = main.union_one(&attachments)?;
            }
            if attachments.is_empty() {
                // Files uploaded without being set as main attachment.
                // XML e-invoices are never exported on their own.
                attachments = recs
                    .recs("attachment_ids")
                    .await?
                    .filtered(|a| {
                        Box::pin(async move {
                            // not (a.mimetype == 'text/plain' and
                            //      guess_mimetype(a.raw or b'').endswith('/xml'))
                            let mimetype = a.get("mimetype").await?;
                            if !mimetype.py_eq(&v!("text/plain")) {
                                return Ok(true);
                            }
                            let raw = a.get("raw").await?;
                            let bytes = raw.as_binary().unwrap_or_default().to_vec();
                            let guessed = odoo_tools::mimetypes::guess_mimetype(&bytes, "");
                            Ok(!guessed.ends_with("/xml"))
                        })
                    })
                    .await?;
            }
            if !attachments.is_empty() {
                let mut documents: Vec<Value> = Vec::new();
                for a in attachments.iter() {
                    let mut document = Object::new();
                    document.insert("filename".to_string(), a.get("name").await?);
                    document.insert("filetype".to_string(), a.get("mimetype").await?);
                    document.insert("content".to_string(), a.get("raw").await?);
                    documents.push(Value::Object(document));
                }
                return Ok(Ret::Value(Value::from_vec(documents)));
            }
            if !recs.recs("attachment_ids").await?.is_empty() {
                return Ok(Ret::Value(v!([])));
            }
            return Ok(call_value(
                recs
                    .call(
                        "_get_invoice_legal_documents_all",
                        &[],
                        &vals! {"allow_fallback": allow_fallback},
                    )
                    .await?,
            )
            .into());
        }

        let main = recs.recs("message_main_attachment_id").await?;
        if recs.get("state").await?.py_eq(&v!("draft")) && !main.is_empty() {
            let mut document = Object::new();
            document.insert("filename".to_string(), main.get("name").await?);
            document.insert("filetype".to_string(), main.get("mimetype").await?);
            document.insert("content".to_string(), main.get("raw").await?);
            return Ok(Ret::Value(v!([document])));
        }

        Ok(call_value(
            recs
                .call(
                    "_get_invoice_legal_documents_all",
                    &[],
                    &vals! {"allow_fallback": allow_fallback},
                )
                .await?,
        )
        .into())
    }
}

method! {
    /// `_get_move_lines_to_report(self)` (account_move.py:8399): the invoice
    /// lines the report shows.
    pub async fn _get_move_lines_to_report(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;

        let lines = recs
            .recs("invoice_line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move {
                    if line.get("display_type").await?.py_eq(&v!("line_section")) {
                        return Ok(true);
                    }
                    // not any([line.parent_id.collapse_composition,
                    //          line.parent_id.parent_id.collapse_composition])
                    // and not any([line.parent_id.collapse_prices,
                    //              line.parent_id.parent_id.collapse_prices])
                    let parent = line.recs("parent_id").await?;
                    let grandparent = parent.recs("parent_id").await?;
                    let collapse_composition = parent.get("collapse_composition").await?.is_truthy()
                        || grandparent.get("collapse_composition").await?.is_truthy();
                    let collapse_prices = parent.get("collapse_prices").await?.is_truthy()
                        || grandparent.get("collapse_prices").await?.is_truthy();
                    Ok(!collapse_composition && !collapse_prices)
                })
            })
            .await?;
        Ok(Ret::Records(lines.sorted(Some("sequence"), false).await?))
    }
}

method! {
    /// `_can_commit()` — `@staticmethod` (account_move.py:8411): helper to
    /// know if we can commit the current transaction or not.
    ///
    /// :returns: True if commit is acceptable, False otherwise.
    pub async fn _can_commit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        todo!(
            "TODO(port): account_move.py:8417 uses modules.module.current_test (unit modules-loading)"
        );
    }
}

method! {
    /// `get_import_templates(self)` — `@api.model` (account_move.py:8419):
    /// the import templates of the move list views, per move type.
    pub async fn get_import_templates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let move_type = recs
            .env()
            .context()
            .get("default_move_type")
            .and_then(Value::as_str)
            .map(str::to_string);
        let templates = match move_type.as_deref() {
            Some("entry") => v!([v!({
                "label": "Template for Misc. Operations",
                "template": "/account/static/xls/misc_operations_import_template.xlsx",
            })]),
            Some("out_invoice") => v!([v!({
                "label": "Template for Invoices",
                "template": "/account/static/xls/customer_invoices_credit_notes_import_template.xlsx",
            })]),
            Some("out_refund") => v!([v!({
                "label": "Template for Credit Notes",
                "template": "/account/static/xls/customer_invoices_credit_notes_import_template.xlsx",
            })]),
            Some("in_invoice") => v!([v!({
                "label": "Template for Bills",
                "template": "/account/static/xls/vendor_bills_refunds_import_template.xlsx",
            })]),
            Some("in_refund") => v!([v!({
                "label": "Template for Refunds",
                "template": "/account/static/xls/vendor_bills_refunds_import_template.xlsx",
            })]),
            _ => v!([]),
        };
        Ok(Ret::Value(templates))
    }
}

method! {
    /// `_get_document_attachments_to_sync(self)` (account_move.py:8451):
    /// return the set of attachments of the move that should be synchronized
    /// with the Documents app.
    pub async fn _get_document_attachments_to_sync(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(recs.recs("message_main_attachment_id").await?))
    }
}

method! {
    /// `get_cash_roundings(self, limit=5)` (account_move.py:8458): returns
    /// the most relevant rounding methods to the current invoice (or active
    /// company if invoice not saved yet).
    pub async fn get_cash_roundings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let limit: i64 = p.get("limit", 5)?;
        p.done()?;

        // should be called only on one invoice (saved or not)
        if recs.len() > 1 {
            return Ok(Ret::Value(Value::Null));
        }

        let cash_rounding = recs.model("account.cash.rounding");
        // domain = CashRounding._check_company_domain(self.company_id or self.env.company)
        let company = recs.recs("company_id").await?;
        let company = if company.is_empty() { recs.env().company().await? } else { company };
        let domain = call_value(
            cash_rounding
                .call("_check_company_domain", &[ids_value(&company)], &Object::new())
                .await?,
        );
        // order = CashRounding._order — the `_order` of the class
        let order = cash_rounding.class().order().to_string();
        let query = cash_rounding
            ._search(&Domain::new(&domain)?, 0, Some(limit), Some(&order), true, false)
            .await?;
        let invoice_cash_rounding = recs.recs("invoice_cash_rounding_id").await?;
        if !invoice_cash_rounding.is_empty() {
            // query.order = SQL("(%s = %s) DESC, %s", query.table.id,
            //                   self.invoice_cash_rounding_id.id, query.order)
            let table_id = query.table().id()?;
            let current_order = query.order().unwrap_or(SQL::new("")?);
            let own_id = invoice_cash_rounding.id()?.as_i64().unwrap_or(0);
            query.set_order(Some(SQL::format(
                "(%s = %s) DESC, %s",
                [
                    SqlArg::Sql(table_id),
                    SqlArg::Value(Value::Int(own_id)),
                    SqlArg::Sql(current_order),
                ],
            )?));
        }
        let table = query.table();
        let rows = recs
            .env()
            .execute_query(
                &query.select(&[table.id()?, table.get("name")?, SQL::new("COUNT(*) OVER ()")?])?,
            )
            .await?;

        let mut records: Vec<Value> = Vec::new();
        for row in &rows {
            let (Some(rounding_method_id), Some(name)) = (row.first(), row.get(1)) else {
                continue;
            };
            let mut entry = Object::new();
            entry.insert("id".to_string(), rounding_method_id.clone());
            entry.insert("display_name".to_string(), name.clone());
            records.push(Value::Object(entry));
        }
        let total_length = rows.first().and_then(|row| row.get(2)).and_then(Value::as_i64).unwrap_or(0);
        let mut result = Object::new();
        result.insert("total_length".to_string(), Value::Int(total_length));
        result.insert("records".to_string(), Value::from_vec(records));
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_document_partner_ident_line(self)` (account_move.py:8491): the
    /// tax / legal identifier line shown on the document report.
    pub async fn _get_document_partner_ident_line(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let partner = recs.recs("partner_id").await?;
        if partner.is_empty() {
            return Ok(Ret::Value(v!("")));
        }

        let company = recs.recs("company_id").await?;
        let vat_label = company
            .recs("account_fiscal_country_id")
            .await?
            .get("vat_label")
            .await?;

        // (tax_ident := self.partner_id._get_preferred_tax_identifier_vals())
        let tax_ident = call_value(
            partner
                .call("_get_preferred_tax_identifier_vals", &[], &Object::new())
                .await?,
        );
        if tax_ident.is_truthy() {
            let tax_ident = tax_ident
                .as_object()
                .ok_or_else(|| OdooError::internal(
                    "_get_preferred_tax_identifier_vals() must return a dict",
                ))?;
            // vat_label or tax_ident.get('category') or 'Tax ID'
            let category = tax_ident.get("category").cloned().unwrap_or(Value::Null);
            let label = if vat_label.is_truthy() {
                vat_label.to_string()
            } else if category.is_truthy() {
                category.to_string()
            } else {
                "Tax ID".to_string()
            };
            let value = tax_ident.get("value").cloned().unwrap_or(Value::Null).to_string();
            return Ok(Ret::Value(Value::from(format!("{label}: {value}"))));
        }

        // (legal_ident := self.partner_id._get_preferred_legal_entity_identifier_vals())
        let legal_ident = call_value(
            partner
                .call("_get_preferred_legal_entity_identifier_vals", &[], &Object::new())
                .await?,
        );
        if legal_ident.is_truthy() {
            let legal_ident = legal_ident
                .as_object()
                .ok_or_else(|| OdooError::internal(
                    "_get_preferred_legal_entity_identifier_vals() must return a dict",
                ))?;
            // legal_ident.get('label') or legal_ident.get('key')
            let label_value = legal_ident.get("label").cloned().unwrap_or(Value::Null);
            let label = if label_value.is_truthy() {
                label_value.to_string()
            } else {
                legal_ident.get("key").cloned().unwrap_or(Value::Null).to_string()
            };
            let value = legal_ident.get("value").cloned().unwrap_or(Value::Null).to_string();
            return Ok(Ret::Value(Value::from(format!("{label}: {value}"))));
        }

        Ok(Ret::Value(v!("")))
    }
}
