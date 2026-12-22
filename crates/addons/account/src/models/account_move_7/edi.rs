//! The EDI export preparation, the discount allocation account, the template
//! reports, the overdue check and the opening-balance statements of
//! `AccountMove` (`odoo/addons/account/models/account_move.py` lines
//! 7829-7959).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{
    call_recs, call_value, ids_value, is_inbound, is_purchase_document, is_sale_document,
};

method! {
    /// `_prepare_edi_vals_to_export(self)` (account_move.py:7829): the
    /// purpose of this helper is to prepare values in order to export an
    /// invoice through the EDI system. This includes the computation of the
    /// tax details for each invoice line that could be very difficult to
    /// handle regarding the computation of the base amount.
    ///
    /// :return: A python dict containing default pre-processed values.
    pub async fn _prepare_edi_vals_to_export(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;

        let mut res = Object::new();
        // 'record': self — the record travels as its ids (contract §14)
        res.insert("record".to_string(), ids_value(recs));
        let balance_multiplicator = if is_inbound(recs, false).await? { -1.0 } else { 1.0 };
        res.insert("balance_multiplicator".to_string(), Value::from(balance_multiplicator));
        let mut invoice_line_vals_list: Vec<Value> = Vec::new();

        // Invoice lines details.
        let product_lines = recs
            .recs("invoice_line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move { Ok(line.get("display_type").await? == v!("product")) })
            })
            .await?;
        let mut index = 1;
        for line in product_lines.iter() {
            let mut line_vals_value = call_value(
                line.call("_prepare_edi_vals_to_export", &[], &Object::new()).await?,
            );
            let line_vals = line_vals_value
                .as_object_mut()
                .ok_or_else(|| OdooError::internal(
                    "account.move.line._prepare_edi_vals_to_export() must return a dict",
                ))?;
            line_vals.insert("index".to_string(), Value::Int(index));
            invoice_line_vals_list.push(line_vals_value);
            index += 1;
        }
        res.insert(
            "invoice_line_vals_list".to_string(),
            Value::from_vec(invoice_line_vals_list.iter().cloned()),
        );

        // Totals.
        let mut total_price_subtotal_before_discount = 0.0;
        let mut total_price_discount = 0.0;
        for line_vals in &invoice_line_vals_list {
            let line_vals = line_vals.as_object().ok_or_else(|| {
                OdooError::internal("account.move.line._prepare_edi_vals_to_export() must return a dict")
            })?;
            let subtotal = line_vals
                .get("price_subtotal_before_discount")
                .ok_or_else(|| OdooError::internal("KeyError: 'price_subtotal_before_discount'"))?
                .to_f64()
                .unwrap_or(0.0);
            let discount = line_vals
                .get("price_discount")
                .ok_or_else(|| OdooError::internal("KeyError: 'price_discount'"))?
                .to_f64()
                .unwrap_or(0.0);
            total_price_subtotal_before_discount += subtotal;
            total_price_discount += discount;
        }
        res.insert(
            "total_price_subtotal_before_discount".to_string(),
            Value::from(total_price_subtotal_before_discount),
        );
        res.insert("total_price_discount".to_string(), Value::from(total_price_discount));

        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_get_discount_allocation_account(self)` (account_move.py:7858): the
    /// account the discount amounts are allocated on, through the fiscal
    /// position of the move.
    pub async fn _get_discount_allocation_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let company = recs.recs("company_id").await?;

        let mut account = recs.model("account.account").browse(());
        if is_sale_document(recs, true).await?
            && company.get("account_discount_expense_allocation_id").await?.is_truthy()
        {
            account = company.recs("account_discount_expense_allocation_id").await?;
        }
        if is_purchase_document(recs, true).await?
            && company.get("account_discount_income_allocation_id").await?.is_truthy()
        {
            account = company.recs("account_discount_income_allocation_id").await?;
        }

        let fiscal_position = recs.recs("fiscal_position_id").await?;
        if !account.is_empty() && !fiscal_position.is_empty() {
            account = call_recs(
                fiscal_position.call("map_account", &[ids_value(&account)], &Object::new()).await?,
                &recs.model("account.account"),
            );
        }
        Ok(Ret::Records(account))
    }
}

method! {
    /// `_get_available_invoice_template_pdf_report_ids(self)`
    /// (account_move.py:7869): helper to get available invoice template pdf
    /// reports.
    pub async fn _get_available_invoice_template_pdf_report_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut moves = recs.clone();

        for move_type in ["out_invoice", "out_refund", "out_receipt"] {
            let mut new_vals = Object::new();
            new_vals.insert("move_type".to_string(), Value::from(move_type));
            let new_move = recs.new_record(new_vals, None, None).await?;
            moves = moves.concat_one(&new_move)?;
        }

        let available_reports = call_recs(
            moves.call("_get_available_action_reports", &[], &Object::new()).await?,
            &recs.model("ir.actions.report"),
        );

        if available_reports.is_empty() {
            return Err(OdooError::user("There is no template that applies to invoices."));
        }

        Ok(Ret::Records(available_reports))
    }
}

method! {
    /// `is_overdue_invoice(self)` (account_move.py:7885): whether this
    /// invoice should be highlighted as overdue to the current user.
    pub async fn is_overdue_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;

        if recs.env().context().get("no_invoice_reminder").is_some_and(Value::is_truthy) {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        if recs.get("move_type").await? != v!("out_invoice") {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        if recs.get("highlight_send_button").await?.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let has_group = call_value(
            recs
                .env()
                .user()
                .call("has_group", &[v!("account.group_account_basic")], &Object::new())
                .await?,
        );
        if !has_group.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        if recs.get("amount_residual").await?.to_f64().unwrap_or(0.0) <= 0.0 {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let invoice_date_due = recs.get("invoice_date_due").await?;
        if !invoice_date_due.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let Some(invoice_date_due) = invoice_date_due.as_date() else {
            return Ok(Ret::Value(Value::Bool(false)));
        };
        let today = date_context_today(recs, None).await?;
        Ok(Ret::Value(Value::from(invoice_date_due < today)))
    }
}

method! {
    /// `_create_opening_balance_bank_statements(self)`
    /// (account_move.py:7897): create opening balance statement lines for
    /// impacted liquidity journals.
    pub async fn _create_opening_balance_bank_statements(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;

        let journal_model = recs.model("account.journal");
        let company = recs.recs("company_id").await?;
        // journals = self.env['account.journal'].search([
        //     *self.env['account.journal']._check_company_domain(self.company_id),
        //     ('type', 'in', {'bank', 'cash', 'credit'}),
        //     ('default_account_id', 'in', self.line_ids.account_id.ids),
        // ])
        let check_company_domain = call_value(
            journal_model
                .call("_check_company_domain", &[ids_value(&company)], &Object::new())
                .await?,
        );
        let mut domain = check_company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        let line_account_ids = recs
            .recs("line_ids")
            .await?
            .mapped_recs("account_id")
            .await?
            .int_ids()?;
        domain.push(v!(["type", "in", v!(["bank", "cash", "credit"])]));
        domain.push(v!(["default_account_id", "in", Value::from_vec(line_account_ids)]));
        let journals = journal_model
            .search(&Value::Array(domain), 0, None, None)
            .await?;

        // journal_by_account_id: `setdefault` keeps the first journal when
        // several bank/cash journals share the same default account, so the
        // behavior is deterministic (ordered pairs keep the Python dict
        // order; the crate has no `indexmap` dependency of its own).
        let mut journal_by_account_id: Vec<(i64, Records)> = Vec::new();
        for journal in journals.iter() {
            let default_account = journal.recs("default_account_id").await?;
            let account_id = default_account.id()?.as_i64().ok_or_else(|| {
                OdooError::internal("the journal default account has no database id")
            })?;
            if !journal_by_account_id.iter().any(|(key, _)| *key == account_id) {
                journal_by_account_id.push((account_id, journal));
            }
        }
        if journal_by_account_id.is_empty() {
            return Ok(Ret::None);
        }

        // unaffected_earnings_account = self.company_id.get_unaffected_earnings_account().id
        let unaffected_earnings_account = call_recs(
            company.call("get_unaffected_earnings_account", &[], &Object::new()).await?,
            &recs.model("account.account"),
        );

        let opening_balance_payment_ref = "Opening balance";

        // lines_by_journal = self.line_ids.filtered(
        //     lambda line: line.account_id.id in journal_by_account_id
        // ).grouped(lambda line: journal_by_account_id[line.account_id.id])
        let mut lines_by_journal: Vec<(i64, Records)> = Vec::new();
        for line in recs.recs("line_ids").await?.iter() {
            let account_id = line
                .recs("account_id")
                .await?
                .id()?
                .as_i64()
                .ok_or_else(|| OdooError::internal("the line account has no database id"))?;
            if !journal_by_account_id.iter().any(|(key, _)| *key == account_id) {
                continue;
            }
            match lines_by_journal.iter_mut().find(|(key, _)| *key == account_id) {
                Some((_, lines)) => *lines = lines.union_one(&line)?,
                None => lines_by_journal.push((account_id, line.browse(()).union_one(&line)?)),
            }
        }

        // existing_bank_statement_lines = dict(self.env['account.bank.statement.line']
        //     ._read_group([...], groupby=['journal_id'], aggregates=['id:recordset']))
        // — the groupby keys are the journals themselves (Python: journal.id)
        let mut journal_ids: Vec<Value> = Vec::new();
        for (account_id, _) in &lines_by_journal {
            let journal = journal_by_account_id
                .iter()
                .find(|(key, _)| key == account_id)
                .map(|(_, journal)| journal)
                .expect("journal known for every line key");
            journal_ids.push(journal.id()?.to_value());
        }
        let st_line_domain = v!([
            v!(["journal_id", "in", Value::from_vec(journal_ids)]),
            v!(["payment_ref", "=", opening_balance_payment_ref]),
        ]);
        let rows = call_value(
            recs
                .model("account.bank.statement.line")
                .call(
                    "_read_group",
                    &[st_line_domain],
                    &vals! {
                        "groupby": v!(["journal_id"]),
                        "aggregates": v!(["id:recordset"]),
                    },
                )
                .await?,
        );
        // the port's `_read_group` returns flat rows: the many2one groupby
        // value is the id, the `id:recordset` aggregate the list of ids
        let mut existing_bank_statement_lines: HashMap<i64, Vec<i64>> = HashMap::new();
        for row in rows.as_slice().unwrap_or(&[]) {
            let Some(parts) = row.as_slice() else {
                return Err(OdooError::internal(
                    "_read_group() must return (journal_id, statement_line_ids) rows",
                ));
            };
            let journal_id = parts
                .first()
                .and_then(Value::as_i64)
                .ok_or_else(|| OdooError::internal("the _read_group groupby value is not an id"))?;
            let line_ids = parts
                .get(1)
                .map(|value| {
                    value
                        .as_slice()
                        .map(|items| items.iter().filter_map(Value::as_i64).collect())
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            existing_bank_statement_lines.insert(journal_id, line_ids);
        }

        for (account_id, opening_lines) in &lines_by_journal {
            let journal = journal_by_account_id
                .iter()
                .find(|(key, _)| key == account_id)
                .map(|(_, journal)| journal.clone())
                .expect("journal known for every line key");
            let balance: f64 = opening_lines
                .mapped("balance")
                .await?
                .iter()
                .map(|value| value.to_f64().unwrap_or(0.0))
                .sum();
            let company_currency = company.recs("currency_id").await?;
            let balance_is_zero = call_value(
                company_currency.call("is_zero", &[Value::from(balance)], &Object::new()).await?,
            )
            .is_truthy();
            if balance_is_zero {
                continue;
            }

            let amount;
            let journal_currency = journal.recs("currency_id").await?;
            if !journal_currency.is_empty() {
                let amount_currency: f64 = opening_lines
                    .mapped("amount_currency")
                    .await?
                    .iter()
                    .map(|value| value.to_f64().unwrap_or(0.0))
                    .sum();
                let amount_is_zero = call_value(
                    journal_currency
                        .call("is_zero", &[Value::from(amount_currency)], &Object::new())
                        .await?,
                )
                .is_truthy();
                if amount_is_zero {
                    continue;
                }
                amount = amount_currency;
            } else {
                amount = balance;
            }

            // statement_line = existing_bank_statement_lines.get(journal)
            let journal_own_id = journal.id()?.as_i64().ok_or_else(|| {
                OdooError::internal("the journal has no database id")
            })?;
            let statement_line_ids =
                existing_bank_statement_lines.get(&journal_own_id).cloned().unwrap_or_default();
            if statement_line_ids.len() == 1 {
                let statement_line =
                    recs.model("account.bank.statement.line").browse(statement_line_ids);
                // Delete statement, statement lines and move so that everything is correctly re-created
                let move_ = statement_line.recs("move_id").await?;
                statement_line.recs("statement_id").await?.unlink().await?;
                move_.call("button_draft", &[], &Object::new()).await?;
                move_.unlink().await?; // Deletes move and statement line
            }

            let date = recs.get("date").await?;
            let journal_id = journal.id()?;
            let mut line_vals = Object::new();
            line_vals.insert("date".to_string(), date.clone());
            line_vals.insert("payment_ref".to_string(), v!("Opening balance"));
            line_vals.insert("amount".to_string(), Value::from(amount));
            line_vals.insert("journal_id".to_string(), journal_id.to_value());
            line_vals.insert("counterpart_account_id".to_string(), ids_value(&unaffected_earnings_account));
            // Command.create({...})
            let create_command = Value::Tuple(vec![
                Value::Int(odoo::value::Command::Create.code()),
                Value::Int(0),
                Value::Object(line_vals),
            ]);
            let mut statement_vals = Object::new();
            statement_vals.insert("name".to_string(), v!("Opening Balance"));
            statement_vals.insert("date".to_string(), date);
            statement_vals.insert("journal_id".to_string(), journal_id.to_value());
            statement_vals.insert("line_ids".to_string(), Value::from_vec([create_command]));
            recs.model("account.bank.statement").create(vec![statement_vals]).await?;
        }

        Ok(Ret::None)
    }
}
