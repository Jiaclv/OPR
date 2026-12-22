//! The journal-entry computes of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 848-1053): the
//! sent/payment-reference state, the accounting date, the journal and company
//! defaults, the number (`name`) and its sequence helpers.

use odoo::prelude::*;
use odoo_orm::fields::field_key;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{call_value, rec_ids_value, sanitize_reference, static_selection_of};

method! {
    /// The `selection` callable of the `qr_code_method` field
    /// (account_move.py:504): `selection=lambda self:
    ///  self.env['res.partner.bank'].get_available_qr_methods_in_sequence()`.
    ///
    /// Python field selection lambdas have no name; the port registers the
    /// lambda as a model method, which is what `SelectionSpec::Method`
    /// resolves.
    pub async fn _selection_qr_code_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let available = recs
            .model("res.partner.bank")
            .call("get_available_qr_methods_in_sequence", &[], &Object::new())
            .await?;
        Ok(Ret::Value(call_value(available)))
    }
}

method! {
    /// `_compute_qr_code_method(self)` (account_move.py:848),
    /// `@api.depends('commercial_partner_id', 'commercial_partner_id.qr_code_method')`.
    pub async fn _compute_qr_code_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let company = mv.recs("company_id").await?;
            let with_company = mv.with_company(&company).await?;
            let qr_code_method = with_company
                .recs("commercial_partner_id")
                .await?
                .get("qr_code_method")
                .await?;
            mv.set("qr_code_method", qr_code_method).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_default_sale_person(self)` (account_move.py:853),
    /// `@api.depends('move_type', 'partner_id')`.
    ///
    /// We want to modify the sale person only when we don't have one and if
    /// the move type corresponds to this condition. If the move doesn't
    /// correspond, we remove the sale person.
    pub async fn _compute_invoice_default_sale_person(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            if !is_sale_document(&mv, true).await? {
                mv.set("invoice_user_id", Value::Bool(false)).await?;
                continue;
            }
            let partner = mv.recs("partner_id").await?;
            if partner.is_empty() {
                continue;
            }
            // `invoice_user_id or partner.user_id or
            //  partner.commercial_partner_id.user_id or
            //  self.env.user._is_internal() and self.env.user or create_uid`
            let mut invoice_user_id = mv.get("invoice_user_id").await?;
            if !invoice_user_id.is_truthy() {
                invoice_user_id = partner.get("user_id").await?;
            }
            if !invoice_user_id.is_truthy() {
                invoice_user_id = partner.recs("commercial_partner_id").await?.get("user_id").await?;
            }
            if !invoice_user_id.is_truthy() {
                let user = recs.env().user();
                let is_internal = call_value(
                    user.call("_is_internal", &[], &Object::new()).await?,
                );
                if is_internal.is_truthy() {
                    invoice_user_id = rec_ids_value(&user)?;
                }
            }
            if !invoice_user_id.is_truthy() {
                invoice_user_id = mv.get("create_uid").await?;
            }
            mv.set("invoice_user_id", invoice_user_id).await?;
        }
        Ok(Ret::None)
    }
}

/// `mv.is_sale_document(include_receipts)` through the dynamic dispatch (the
/// Python method is defined after line 1581).
pub(crate) async fn is_sale_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_sale_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `mv.is_purchase_document(include_receipts)` through the dynamic dispatch
/// (the Python method is defined after line 1581).
pub(crate) async fn is_purchase_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_purchase_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

method! {
    /// `_compute_is_being_sent(self)` (account_move.py:870),
    /// `@api.depends('sending_data')`.
    pub async fn _compute_is_being_sent(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let sending_data = mv.get("sending_data").await?;
            mv.set("is_being_sent", Value::Bool(sending_data.is_truthy())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_move_sent_values(self)` (account_move.py:875),
    /// `@api.depends('is_move_sent')`.
    pub async fn _compute_move_sent_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let is_move_sent = mv.get("is_move_sent").await?;
            let value = if is_move_sent.is_truthy() { v!("sent") } else { v!("not_sent") };
            mv.set("move_sent_values", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_payment_reference(self)` (account_move.py:882).
    pub async fn _compute_payment_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let candidates = recs
            .filtered(|m| {
                Box::pin(async move {
                    let state = m.get("state").await?;
                    let move_type = m.get("move_type").await?;
                    let payment_reference = m.get("payment_reference").await?;
                    Ok(state == v!("posted")
                        && move_type == v!("out_invoice")
                        && !payment_reference.is_truthy())
                })
            })
            .await?;
        for mv in candidates.iter() {
            let reference = call_value(
                mv.call("_get_invoice_computed_reference", &[], &Object::new()).await?,
            );
            mv.set("payment_reference", reference).await?;
        }
        // self._inverse_payment_reference() — the `def` is after line 1581
        // (unit account-mdl-account_move_3)
        recs.call("_inverse_payment_reference", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sanitize_payment_reference(self)` (account_move.py:892),
    /// `@api.depends('payment_reference', 'ref')`.
    pub async fn _compute_sanitize_payment_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            // Python: `move.payment_reference or move.ref or ''`
            let payment_reference = mv.get("payment_reference").await?;
            let reference = mv.get("ref").await?;
            let source = if payment_reference.is_truthy() {
                payment_reference.to_string()
            } else if reference.is_truthy() {
                reference.to_string()
            } else {
                String::new()
            };
            mv.set("sanitize_payment_reference", sanitize_reference(&source)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_accounting_date_source(self)` (account_move.py:903).
    pub async fn _get_accounting_date_source(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let invoice_date = recs.get("invoice_date").await?;
        let date = if invoice_date.is_truthy() {
            invoice_date
        } else {
            recs.get("date").await?
        };
        Ok(Ret::Value(date))
    }
}

method! {
    /// `_compute_date(self)` (account_move.py:908),
    /// `@api.depends('invoice_date', 'company_id', 'move_type',
    /// 'taxable_supply_date')`.
    pub async fn _compute_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let accounting_date_value = call_value(
                mv.call("_get_accounting_date_source", &[], &Object::new()).await?,
            );
            let is_invoice = call_value(
                mv.call("is_invoice", &[v!(true)], &Object::new()).await?,
            );
            if !accounting_date_value.is_truthy() || !is_invoice.is_truthy() {
                let date = mv.get("date").await?;
                if !date.is_truthy() {
                    let today = date_context_today(&mv, None).await?;
                    mv.set("date", Value::from(today)).await?;
                }
                continue;
            }
            let mut accounting_date = accounting_date_value.clone();
            if !is_sale_document(&mv, true).await? {
                let affect_tax_report = call_value(
                    mv.call("_affect_tax_report", &[], &Object::new()).await?,
                );
                accounting_date = call_value(
                    mv.call("_get_accounting_date", &[accounting_date_value, affect_tax_report], &Object::new())
                        .await?,
                );
            }
            let move_date = mv.get("date").await?;
            if accounting_date.is_truthy() && !accounting_date.py_eq(&move_date) {
                mv.set("date", accounting_date.clone()).await?;
                // _affect_tax_report may trigger premature recompute of line_ids.date
                let line_ids = mv.recs("line_ids").await?;
                recs.env()
                    .add_to_compute(&field_key("account.move.line", "date"), &line_ids)?;
                // might be protected because `_get_accounting_date` requires the `name`
                recs.env().add_to_compute(&field_key("account.move", "name"), &mv)?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_auto_post_until(self)` (account_move.py:925),
    /// `@api.depends('auto_post')`.
    pub async fn _compute_auto_post_until(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let auto_post = record.get("auto_post").await?;
            if auto_post == v!("no") || auto_post == v!("at_date") {
                record.set("auto_post_until", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_hide_post_button(self)` (account_move.py:931),
    /// `@api.depends('date', 'auto_post')`.
    pub async fn _compute_hide_post_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let state = record.get("state").await?;
            let auto_post = record.get("auto_post").await?;
            let date = record.get("date").await?;
            let mut hide = state != v!("draft");
            if !hide && auto_post != v!("no") && date.is_truthy() {
                // `record.date > fields.Date.context_today(record)`
                let today = date_context_today(&record, None).await?;
                hide = date.as_date().map(|d| d > today).unwrap_or(false);
            }
            record.set("hide_post_button", Value::Bool(hide)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_company_id(self)` (account_move.py:938),
    /// `@api.depends('journal_id')`.
    pub async fn _compute_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let env_company = recs.env().company().await?;
        let env_company_parents = env_company.recs("parent_ids").await?;
        for mv in recs.iter() {
            let journal_company = mv.recs("journal_id").await?.recs("company_id").await?;
            let move_company_parents = mv.recs("company_id").await?.recs("parent_ids").await?;
            // `if move.journal_id.company_id not in move.company_id.parent_ids:`
            if !move_company_parents.contains(&journal_company)? {
                // `(journal_company in self.env.company.parent_ids and self.env.company)
                //  or journal_company or self.env.company`
                let company = if env_company_parents.contains(&journal_company)? {
                    env_company.clone()
                } else if !journal_company.is_empty() {
                    journal_company.clone()
                } else {
                    env_company.clone()
                };
                mv.set("company_id", rec_ids_value(&company)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_journal_id(self)` (account_move.py:948),
    /// `@api.depends('move_type', 'origin_payment_id', 'statement_line_id')`.
    pub async fn _compute_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let candidates = recs
            .filtered(|r| {
                Box::pin(async move {
                    let journal_type = r.recs("journal_id").await?.get("type").await?;
                    let valid_types = _get_valid_journal_types_inner(r).await?;
                    Ok(!valid_types.iter().any(|valid| journal_type.py_eq(&Value::from(valid.as_str()))))
                })
            })
            .await?;
        for mv in candidates.iter() {
            let journal = call_value(
                mv.call("_search_default_journal", &[], &Object::new()).await?,
            );
            mv.set("journal_id", journal).await?;
        }
        Ok(Ret::None)
    }
}

/// The body of `_get_valid_journal_types` (account_move.py:952).
async fn _get_valid_journal_types_inner(recs: &Records) -> OdooResult<Vec<String>> {
    if is_sale_document(recs, true).await? {
        return Ok(vec!["sale".to_string()]);
    }
    if is_purchase_document(recs, true).await? {
        return Ok(vec!["purchase".to_string()]);
    }
    let origin_payment_id = recs.get("origin_payment_id").await?;
    let statement_line_id = recs.get("statement_line_id").await?;
    let context_is_payment = recs
        .env()
        .context()
        .get("is_payment")
        .cloned()
        .unwrap_or(Value::Bool(false));
    let context_is_statement_line = recs
        .env()
        .context()
        .get("is_statement_line")
        .cloned()
        .unwrap_or(Value::Bool(false));
    if origin_payment_id.is_truthy()
        || statement_line_id.is_truthy()
        || context_is_payment.is_truthy()
        || context_is_statement_line.is_truthy()
    {
        return Ok(vec![
            "bank".to_string(),
            "cash".to_string(),
            "credit".to_string(),
        ]);
    }
    Ok(vec!["general".to_string()])
}

method! {
    /// `_get_valid_journal_types(self)` (account_move.py:952).
    pub async fn _get_valid_journal_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let types = _get_valid_journal_types_inner(recs).await?;
        Ok(Ret::Value(Value::from_vec(types)))
    }
}

method! {
    /// `_search_default_journal(self)` (account_move.py:961).
    pub async fn _search_default_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `if self.statement_line_ids.statement_id.journal_id:
        //      return self.statement_line_ids.statement_id.journal_id[:1]`
        let statement_journal = recs
            .recs("statement_line_ids")
            .await?
            .recs("statement_id")
            .await?
            .recs("journal_id")
            .await?;
        if !statement_journal.is_empty() {
            return Ok(Ret::Records(statement_journal.slice(0, Some(1))));
        }

        let journal_types = _get_valid_journal_types_inner(recs).await?;
        let move_company = recs.recs("company_id").await?;
        let company = if move_company.is_empty() {
            recs.env().company().await?
        } else {
            move_company
        };
        let company_ids = rec_ids_value(&company)?;
        let company_check_domain = match recs
            .model("account.journal")
            .call("_check_company_domain", &[company_ids.clone()], &Object::new())
            .await?
        {
            Ret::Value(domain) => domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut domain = company_check_domain;
        domain.push(v!(["type", "in", Value::from_vec(journal_types.iter().map(Value::from))]));

        let mut journal: Option<Records> = None;
        // the currency is not a hard dependence, it triggers via manual add_to_compute
        // avoid computing the currency before all it's dependences are set (like the journal...)
        // Python: `self.id in self._fields['currency_id']._get_cache(self.env)`
        let currency_field = recs.class().get_field("currency_id")?;
        if recs.env().cache().contains(recs, &currency_field).await? {
            recs.ensure_one()?;
            let currency_id = recs.get("currency_id").await?.to_i64();
            let currency_id = match currency_id {
                Some(id) if id != 0 => Some(id),
                _ => recs
                    .env()
                    .context()
                    .get("default_currency_id")
                    .and_then(Value::as_i64),
            };
            if let Some(currency_id) = currency_id {
                let company_currency_id = company
                    .recs("currency_id")
                    .await?
                    .get("id")
                    .await?
                    .to_i64();
                if company_currency_id != Some(currency_id) {
                    let mut currency_domain = domain.clone();
                    currency_domain.push(v!(["currency_id", "=", currency_id]));
                    journal = Some(
                        recs.model("account.journal")
                            .search(&Value::from_vec(currency_domain), 0, Some(1), None)
                            .await?,
                    );
                }
            }
        }

        let journal = match journal {
            Some(journal) if !journal.is_empty() => journal,
            _ => {
                recs.model("account.journal")
                    .search(&Value::from_vec(domain), 0, Some(1), None)
                    .await?
            }
        };

        if journal.is_empty() {
            let display_name = company.get("display_name").await?.to_string();
            let error_msg = call_value(
                recs.model("account.journal")
                    .call(
                        "_build_no_journal_error_msg",
                        &[v!(display_name), Value::from_vec(journal_types.iter().map(Value::from))],
                        &Object::new(),
                    )
                    .await?,
            );
            return Err(OdooError::user(error_msg.to_string()));
        }

        Ok(Ret::Records(journal))
    }
}

method! {
    /// `_compute_is_storno(self)` (account_move.py:991),
    /// `@api.depends('move_type')`.
    pub async fn _compute_is_storno(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let is_storno = mv.get("is_storno").await?;
            let mut value = is_storno.is_truthy();
            if !value {
                // `move.is_refund() and move.company_id.account_storno`
                let is_refund = call_value(mv.call("is_refund", &[], &Object::new()).await?);
                value = is_refund.is_truthy()
                    && mv.recs("company_id").await?.get("account_storno").await?.is_truthy();
            }
            mv.set("is_storno", Value::Bool(value)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_suitable_journal_ids(self)` (account_move.py:996),
    /// `@api.depends('company_id', 'invoice_filter_type_domain')`.
    pub async fn _compute_suitable_journal_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let groups = recs
            .grouped(|m| async move {
                let move_type = m.get("move_type").await?;
                let company = m.recs("company_id").await?;
                Ok(Value::Tuple(vec![move_type, rec_ids_value(&company)?]))
            })
            .await?;
        for (_key, (key_value, moves)) in groups {
            // Python destructures `(move_type, company)` out of the key
            let key = key_value.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            let move_type = key.first().cloned().unwrap_or(Value::Null);
            let company = key.get(1).cloned().unwrap_or(Value::Bool(false));
            let suitable = call_value(
                recs.call("_get_suitable_journal_ids", &[move_type, company], &Object::new())
                    .await?,
            );
            moves.set("suitable_journal_ids", suitable).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_name(self)` (account_move.py:1001),
    /// `@api.depends('posted_before', 'state', 'journal_id', 'date',
    /// 'move_type', 'origin_payment_id')`.
    pub async fn _compute_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self = self.sorted(lambda m: (m.date, m.ref or '', m._origin.id))`
        let sorted = recs
            .sorted_by(
                |m| async move {
                    let date = m.get("date").await?;
                    let reference = m.get("ref").await?;
                    let reference = if reference.is_truthy() { reference } else { v!("") };
                    let origin_id = m.origin().id()?;
                    Ok(Value::Tuple(vec![date, reference, origin_id.to_value()]))
                },
                false,
            )
            .await?;

        for mv in sorted.iter() {
            let state = mv.get("state").await?;
            if state == v!("cancel") {
                continue;
            }

            let name = mv.get("name").await?;
            let move_has_name = name.is_truthy() && name != v!("/");
            let posted_before = mv.get("posted_before").await?;
            // `_sequence_matches_date` belongs to sequence.mixin
            // (account/models/sequence_mixin.py)
            let sequence_matches_date = call_value(
                mv.call("_sequence_matches_date", &[], &Object::new()).await?,
            );
            if !posted_before.is_truthy() && !sequence_matches_date.is_truthy() {
                // The name does not match the date and the move is not the first in the period:
                // Reset to draft
                mv.set("name", Value::Bool(false)).await?;
                continue;
            }
            let date = mv.get("date").await?;
            if date.is_truthy() && !move_has_name && state != v!("draft") {
                // `_set_next_sequence` belongs to sequence.mixin
                mv.call("_set_next_sequence", &[], &Object::new()).await?;
            }
        }

        // self._inverse_name() — the `def` is after line 1581 (unit
        // account-mdl-account_move_3)
        sorted.call("_inverse_name", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_name_placeholder(self)` (account_move.py:1020),
    /// `@api.depends('date', 'journal_id', 'move_type', 'name', 'posted_before',
    /// 'sequence_number', 'sequence_prefix', 'state')`.
    pub async fn _compute_name_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let name = mv.get("name").await?;
            let date = mv.get("date").await?;
            let last_sequence = call_value(
                mv.call("_get_last_sequence", &[], &Object::new()).await?,
            );
            if (!name.is_truthy() || name == v!("/")) && date.is_truthy() && !last_sequence.is_truthy() {
                // `sequence_format_string, sequence_format_values =
                //      move._get_next_sequence_format()`
                let ret = mv.call("_get_next_sequence_format", &[], &Object::new()).await?;
                let (format_string, mut format_values) = split_format_tuple(&call_value(ret))?;
                // `sequence_format_values['seq'] = sequence_format_values['seq'] + 1`
                let seq = format_values.get("seq").cloned().unwrap_or(v!(0));
                format_values.insert("seq".to_string(), Value::from(seq.to_i64().unwrap_or(0) + 1));
                mv.set("name_placeholder", py_str_format(&format_string, &format_values)?)
                    .await?;
            } else {
                mv.set("name_placeholder", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The `(format_string, format_values)` tuple `_get_next_sequence_format`
/// returns through the dynamic dispatch.
fn split_format_tuple(value: &Value) -> OdooResult<(String, Object)> {
    let Some(items) = value.as_slice() else {
        return Err(OdooError::internal(
            "_get_next_sequence_format did not return a (format_string, format_values) tuple",
        ));
    };
    let format_string = items.first().map(Value::to_string).unwrap_or_default();
    let format_values = items
        .get(1)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    Ok((format_string, format_values))
}

/// Python `format_string.format(**format_values)` for the format strings the
/// sequence machinery builds (`{prefix1}`, `{month:02d}`, `{seq:0{seq_length}d}`,
/// ...). Supports plain `{name}` placeholders and the zero-padded integer spec
/// `{name:0{length}d}` (a trailing `d` allowed); any other spec is an internal
/// error, like an unknown placeholder would be in Python.
pub(crate) fn py_str_format(format_string: &str, format_values: &Object) -> OdooResult<String> {
    let mut out = String::with_capacity(format_string.len());
    let mut chars = format_string.chars().peekable();
    while let Some(current) = chars.next() {
        if current != '{' {
            out.push(current);
            continue;
        }
        // the placeholder up to its closing `}`, counting the nested braces
        // of specs like `{seq:0{seq_length}d}`
        let mut placeholder = String::new();
        let mut depth = 1usize;
        for c in chars.by_ref() {
            if c == '{' {
                depth += 1;
            } else if c == '}' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            placeholder.push(c);
        }
        let (name, spec) = match placeholder.split_once(':') {
            Some((name, spec)) => (name.to_string(), Some(spec.to_string())),
            None => (placeholder, None),
        };
        let value = format_values.get(&name).cloned().unwrap_or(Value::Null);
        let Some(spec) = spec else {
            out.push_str(&value.to_string());
            continue;
        };
        // resolve the nested `{length}` of specs like `0{seq_length}d`
        let mut spec_resolved = String::new();
        let mut spec_chars = spec.chars().peekable();
        while let Some(c) = spec_chars.next() {
            if c == '{' {
                let mut nested = String::new();
                for c in spec_chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                    nested.push(c);
                }
                let nested_value = format_values.get(&nested).cloned().unwrap_or(Value::Null);
                spec_resolved.push_str(&nested_value.to_string());
            } else {
                spec_resolved.push(c);
            }
        }
        // the specs generated by `_get_sequence_format_param` are
        // zero-padded integers: `0<len>d`
        let digits = spec_resolved.trim_end_matches('d');
        let Some(length) = digits.strip_prefix('0').and_then(|rest| rest.parse::<usize>().ok()) else {
            return Err(OdooError::internal(format!(
                "unsupported format spec {spec:?} in a sequence format string"
            )));
        };
        let as_int = value.to_i64().unwrap_or(0);
        out.push_str(&format!("{:0width$}", as_int, width = length));
    }
    Ok(out)
}

method! {
    /// `_compute_highest_name(self)` (account_move.py:1030),
    /// `@api.depends('journal_id', 'date')`.
    pub async fn _compute_highest_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // `_get_last_sequence` belongs to sequence.mixin
            let highest_name = call_value(
                record.call("_get_last_sequence", &[], &Object::new()).await?,
            );
            record.set("highest_name", highest_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_made_sequence_gap(self)` (account_move.py:1035).
    ///
    /// Deprecated with "use `made_sequence_gap` is not computed anymore, use
    /// `_update_sequence_made_gap` instead" — the Python body is `pass`.
    pub async fn _compute_made_sequence_gap(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_type_name(self)` (account_move.py:1040),
    /// `@api.depends_context('lang')` + `@api.depends('move_type')`.
    pub async fn _compute_type_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `dict(self._fields['move_type']._description_selection(self.env),
        //       out_invoice=_('Invoice'), out_refund=_('Credit Note'))` — the
        // translations are kept as their English source text
        let field = recs.class().get_field("move_type")?;
        let mut mapping: Vec<(String, String)> = static_selection_of(&field);
        mapping.push(("out_invoice".to_string(), "Invoice".to_string()));
        mapping.push(("out_refund".to_string(), "Credit Note".to_string()));

        for record in recs.iter() {
            let move_type = record.get("move_type").await?.to_string();
            let type_name = mapping
                .iter()
                .find(|(value, _)| *value == move_type)
                .map(|(_, label)| label.clone())
                .unwrap_or_default();
            record.set("type_name", type_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_secured(self)` (account_move.py:1051),
    /// `@api.depends('inalterable_hash')`.
    pub async fn _compute_secured(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let inalterable_hash = mv.get("inalterable_hash").await?;
            mv.set("secured", Value::Bool(inalterable_hash.is_truthy())).await?;
        }
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_reference_matches_re_sub() {
        // `re.sub('[^a-zA-Z0-9]', '', ...)` of `_compute_sanitize_payment_reference`
        assert_eq!(sanitize_reference("INV/2024/00042"), "INV202400042");
        assert_eq!(sanitize_reference("a-b c_1!"), "abc1");
        assert_eq!(sanitize_reference(""), "");
    }

    #[test]
    fn test_py_str_format_sequence_specs() {
        let mut values = Object::new();
        values.insert("prefix1".to_string(), v!("INV/"));
        values.insert("year".to_string(), v!(2024));
        values.insert("month".to_string(), v!(7));
        values.insert("seq".to_string(), v!(42));
        values.insert("seq_length".to_string(), v!(5));
        values.insert("year_length".to_string(), v!(4));
        assert_eq!(
            py_str_format(
                "{prefix1}{year:0{year_length}d}/{month:02d}/{seq:0{seq_length}d}",
                &values,
            )
            .unwrap(),
            "INV/2024/07/00042",
        );
        assert_eq!(py_str_format("{prefix1}", &values).unwrap(), "INV/");
        // an unsupported spec is an internal error, not a silent fallback
        assert!(py_str_format("{seq:>5d}", &values).is_err());
    }

    #[test]
    fn test_split_format_tuple_shapes() {
        let tuple = v!(("{prefix}", v!({"seq": 1})));
        let (format_string, values) = split_format_tuple(&tuple).unwrap();
        assert_eq!(format_string, "{prefix}");
        assert_eq!(values.get("seq").and_then(Value::as_i64), Some(1));
    }
}
