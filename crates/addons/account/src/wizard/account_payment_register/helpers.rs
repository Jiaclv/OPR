//! Port of `odoo/addons/account/wizard/account_payment_register.py`, the
//! HELPERS section (lines 181-324) and the batch plumbing: `_get_batches`
//! (line 410), `_get_batch_account` (line 1415),
//! `_get_next_payment_date_in_context` (line 1382) and the `payment_date`
//! default (unit account-wiz-account_payment_register).

use odoo::prelude::*;

use odoo_orm::fields_temporal::{date_context_today, date_to_date};
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{
    batches_of_value, ids_list_value_of, ids_of_value, min_by_parent_chain, m2o_id_value, pv,
    rec_ids_value_of, ret_bool, ret_records, ret_value, Batch,
};

/// Python `a or b or c`: the first truthy value (the last one when all are
/// falsy).
fn first_truthy(values: &[Value]) -> Value {
    for value in values {
        if value.is_truthy() {
            return value.clone();
        }
    }
    values.last().cloned().unwrap_or(Value::Bool(false))
}

/// The batch of a serialized `batch_result` argument (the callers pass one
/// batch).
fn one_batch(recs: &Records, value: &Value) -> OdooResult<Batch> {
    let mut batches = batches_of_value(recs, value)?;
    batches
        .pop()
        .ok_or_else(|| OdooError::internal("a serialized batch_result carries no batch"))
}

/// The label of one move: `move.payment_reference or move.ref or move.name`.
async fn move_label(move_: &Records) -> OdooResult<Value> {
    Ok(first_truthy(&[
        move_.get("payment_reference").await?,
        move_.get("ref").await?,
        move_.get("name").await?,
    ]))
}

/// `self.env['account.journal'].search([*_check_company_domain(company), ('type',
/// 'in', ('bank', 'cash', 'credit'))])`: the journals of the companies.
async fn search_company_journals(recs: &Records, company: &Records) -> OdooResult<Records> {
    let check_domain = ret_value(
        recs.model("account.journal")
            .call("_check_company_domain", &[rec_ids_value_of(company)?], &Object::new())
            .await?,
        "account.journal._check_company_domain",
    )?;
    let empty = Vec::new();
    let mut domain = check_domain.as_slice().unwrap_or(&empty).to_vec();
    domain.push(v!(["type", "in", v!(["bank", "cash", "credit"])]));
    recs.model("account.journal").search(&Value::from_vec(domain), 0, None, None).await
}

odoo_orm::method! {
    /// The `payment_date` default (Python: `default=fields.Date.context_today`,
    /// account_payment_register.py:18): the current date in the user's timezone.
    pub async fn _default_payment_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::from(date_context_today(recs, None).await?)))
    }
}

odoo_orm::method! {
    /// `_get_communication(self, lines)` (account_payment_register.py:186) —
    /// `@api.model`: helper to compute the communication based on lines.
    ///
    /// `lines`: a recordset of the `account.move.line`'s that will be
    /// reconciled; returns a string representing a communication to be set on
    /// payment. The `lines` argument travels as ids (a `Records` cannot travel
    /// in a `Value`).
    pub async fn _get_communication(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let lines_value: Value = p.get("lines", Value::Bool(false))?;
        p.done()?;
        let lines = recs.model("account.move.line").browse(ids_of_value(&lines_value));
        let moves = lines.recs("move_id").await?;
        if moves.len() == 1 {
            return Ok(Ret::Value(move_label(&moves.at(0)?).await?));
        }
        // any(move.is_outbound() for move in lines.move_id)
        let mut any_outbound = false;
        for move_ in moves.iter() {
            if ret_bool(move_.call("is_outbound", &[], &Object::new()).await?, "move.is_outbound")? {
                any_outbound = true;
                break;
            }
        }
        if any_outbound {
            // outgoing payments references should use moves references:
            // labels = {move.payment_reference or move.ref or move.name for move in lines.move_id}
            let mut labels: std::collections::HashSet<String> = std::collections::HashSet::new();
            for move_ in moves.iter() {
                let label = move_label(&move_).await?;
                if label.is_truthy() {
                    labels.insert(label.to_string());
                }
            }
            let mut sorted_labels: Vec<String> = labels.into_iter().collect();
            sorted_labels.sort();
            return Ok(Ret::Value(Value::from(sorted_labels.join(", "))));
        }
        let company = recs.recs("company_id").await?;
        Ok(Ret::Value(ret_value(
            company.call("get_next_batch_payment_communication", &[], &Object::new()).await?,
            "company.get_next_batch_payment_communication",
        )?))
    }
}

odoo_orm::method! {
    /// `_get_batch_available_journals(self, batch_result)` (account_payment_register.py:203)
    /// — `@api.model`: helper to compute the available journals based on the
    /// batch. `batch_result`: a batch computed by '_get_batches'; returns a
    /// recordset of account.journal.
    pub async fn _get_batch_available_journals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_value: Value = p.get("batch_result", Value::Bool(false))?;
        p.done()?;
        let batch = one_batch(recs, &batch_value)?;
        let payment_type = pv(&batch.payment_values, "payment_type");
        let company = batch.lines.recs("company_id").await?;
        let journals = search_company_journals(recs, &company).await?;
        if payment_type == v!("inbound") {
            Ok(Ret::Records(journals.filtered_field("inbound_payment_method_line_ids").await?))
        } else {
            Ok(Ret::Records(journals.filtered_field("outbound_payment_method_line_ids").await?))
        }
    }
}

odoo_orm::method! {
    /// `_get_batch_journal(self, batch_result)` (account_payment_register.py:221)
    /// — `@api.model`: helper to compute the journal based on the batch.
    /// `batch_result`: a batch computed by '_get_batches'; returns an
    /// account.journal record.
    pub async fn _get_batch_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_value: Value = p.get("batch_result", Value::Bool(false))?;
        p.done()?;
        let batch = one_batch(recs, &batch_value)?;
        let foreign_currency_id = pv(&batch.payment_values, "currency_id");
        let partner_bank_id = pv(&batch.payment_values, "partner_bank_id");
        let company = min_by_parent_chain(&batch.lines.recs("company_id").await?, false).await?;

        let currency_domain = vec![v!(["currency_id", "=", foreign_currency_id.clone()])];
        let partner_bank_domain = vec![v!(["bank_account_id", "=", partner_bank_id.clone()])];

        let check_domain = ret_value(
            recs.model("account.journal")
                .call("_check_company_domain", &[rec_ids_value_of(&company)?], &Object::new())
                .await?,
            "account.journal._check_company_domain",
        )?;
        let available_journal_ids = recs.recs("available_journal_ids").await?;
        let empty = Vec::new();
        let mut default_domain = check_domain.as_slice().unwrap_or(&empty).to_vec();
        default_domain.push(v!(["type", "in", v!(["bank", "cash", "credit"])]));
        default_domain.push(v!(["id", "in", Value::from_vec(ids_list_value_of(&available_journal_ids))]));

        let extra_domains: Vec<Vec<Value>> = if partner_bank_id.is_truthy() {
            let mut both = currency_domain.clone();
            both.extend(partner_bank_domain.clone());
            vec![both, partner_bank_domain.clone(), currency_domain.clone(), Vec::new()]
        } else {
            vec![currency_domain.clone(), Vec::new()]
        };

        for extra_domain in extra_domains {
            let mut domain = default_domain.clone();
            domain.extend(extra_domain);
            let journal = recs.model("account.journal").search(&Value::from_vec(domain), 0, Some(1), None).await?;
            if !journal.is_empty() {
                return Ok(Ret::Records(journal));
            }
        }

        Ok(Ret::Records(recs.model("account.journal")))
    }
}

odoo_orm::method! {
    /// `_get_batch_available_partner_banks(self, batch_result, journal)`
    /// (account_payment_register.py:262) — `@api.model`. The `journal`
    /// argument travels as ids (a `Records` cannot travel in a `Value`).
    pub async fn _get_batch_available_partner_banks(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_value: Value = p.get("batch_result", Value::Bool(false))?;
        let journal_value: Value = p.get("journal", Value::Bool(false))?;
        p.done()?;
        let batch = one_batch(recs, &batch_value)?;
        let journal = recs.model("account.journal").browse(ids_of_value(&journal_value));

        // A specific bank account is set on the journal. The user must use this one.
        if pv(&batch.payment_values, "payment_type") == v!("inbound") {
            // Receiving money on a bank account linked to the journal.
            return Ok(Ret::Records(journal.recs("bank_account_id").await?));
        }
        let company = min_by_parent_chain(&batch.lines.recs("company_id").await?, true).await?;
        // Sending money to a bank account owned by a partner.
        let banks = batch.lines.recs("partner_id").await?.recs("bank_ids").await?;
        let company_id = company.id()?.to_value();
        let banks = banks
            .filtered(|bank| {
                let company_id = company_id.clone();
                Box::pin(async move {
                    // x.company_id.id in (False, company.id)
                    let bank_company_id = bank.get("company_id").await?;
                    Ok(bank_company_id == Value::Bool(false) || bank_company_id.py_eq(&company_id))
                })
            })
            .await?;
        Ok(Ret::Records(banks.origin()))
    }
}

/// The batch key of `_get_line_batch_key` (`BatchKey` plays the role of the
/// Python `frozendict`, the map key of `_compute_batches`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BatchKey {
    pub(crate) partner_id: Option<i64>,
    pub(crate) account_id: Option<i64>,
    pub(crate) currency_id: Option<i64>,
    pub(crate) partner_bank_id: Option<i64>,
    pub(crate) partner_type: String,
}

/// Parse the dict `_get_line_batch_key` returns into a hashable key.
pub(crate) fn batch_key_of(object: &Object) -> OdooResult<BatchKey> {
    let key_id = |name: &str| -> Option<i64> {
        match object.get(name) {
            Some(Value::Int(id)) => Some(*id),
            _ => None, // False when the many2one is empty
        }
    };
    Ok(BatchKey {
        partner_id: key_id("partner_id"),
        account_id: key_id("account_id"),
        currency_id: key_id("currency_id"),
        partner_bank_id: key_id("partner_bank_id"),
        partner_type: object
            .get("partner_type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

odoo_orm::method! {
    /// `_get_line_batch_key(self, line)` (account_payment_register.py:275) —
    /// `@api.model`: turn the line passed as parameter to a dictionary defining
    /// on which way the lines will be grouped together. The `line` argument
    /// travels as ids; the returned dict carries ids too (`False` for an empty
    /// many2one).
    pub async fn _get_line_batch_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let line_value: Value = p.get("line", Value::Bool(false))?;
        p.done()?;
        let line = recs.model("account.move.line").browse(ids_of_value(&line_value));
        let move_ = line.recs("move_id").await?;

        let mut partner_bank_account = recs.model("res.partner.bank");
        let invoice_kwargs = vals! {"include_receipts": true};
        if ret_bool(
            move_.call("is_invoice", &[], &invoice_kwargs).await?,
            "move.is_invoice",
        )? {
            partner_bank_account = move_.recs("partner_bank_id").await?.origin();
        }

        let account_type = line.get("account_type").await?;
        let mut batch_key = Object::new();
        batch_key.insert(
            "partner_id".to_string(),
            m2o_id_value(&line.recs("partner_id").await?),
        );
        batch_key.insert(
            "account_id".to_string(),
            m2o_id_value(&line.recs("account_id").await?),
        );
        batch_key.insert(
            "currency_id".to_string(),
            m2o_id_value(&line.recs("currency_id").await?),
        );
        batch_key.insert("partner_bank_id".to_string(), m2o_id_value(&partner_bank_account));
        batch_key.insert(
            "partner_type".to_string(),
            if account_type == v!("asset_receivable") { v!("customer") } else { v!("supplier") },
        );
        Ok(Ret::Value(Value::Object(batch_key)))
    }
}

odoo_orm::method! {
    /// `_get_wizard_values_from_batch(self, batch_result)` (account_payment_register.py:295)
    /// — `@api.model`: extract values from the batch passed as parameter (see
    /// '_get_batches') to be mounted in the wizard view; returns a dictionary
    /// containing valid fields.
    pub async fn _get_wizard_values_from_batch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_value: Value = p.get("batch_result", Value::Bool(false))?;
        p.done()?;
        let batch = one_batch(recs, &batch_value)?;
        let lines = batch.lines.clone();
        let sibling = ret_bool(
            recs.call("_from_sibling_companies", &[rec_ids_value_of(&lines)?], &Object::new()).await?,
            "_from_sibling_companies",
        )?;
        let companies = lines.recs("company_id").await?;
        let company = if sibling {
            companies.recs("root_id").await?
        } else {
            min_by_parent_chain(&companies, true).await?
        };

        let source_amount = super::sum_mapped(&lines, "amount_residual").await?.abs();
        let currency_id = pv(&batch.payment_values, "currency_id");
        let company_currency_id = company.recs("currency_id").await?;
        let source_amount_currency = if currency_id.py_eq(&m2o_id_value(&company_currency_id)) {
            source_amount
        } else {
            super::sum_mapped(&lines, "amount_residual_currency").await?.abs()
        };

        let mut values = Object::new();
        values.insert("company_id".to_string(), m2o_id_value(&company));
        values.insert("partner_id".to_string(), pv(&batch.payment_values, "partner_id"));
        values.insert("partner_type".to_string(), pv(&batch.payment_values, "partner_type"));
        values.insert("payment_type".to_string(), pv(&batch.payment_values, "payment_type"));
        values.insert("source_currency_id".to_string(), currency_id);
        values.insert("source_amount".to_string(), Value::from(source_amount));
        values.insert("source_amount_currency".to_string(), Value::from(source_amount_currency));
        Ok(Ret::Value(Value::Object(values)))
    }
}

odoo_orm::method! {
    /// `_from_sibling_companies(self, lines)` (account_payment_register.py:322)
    /// — `@api.model`. The `lines` argument travels as ids.
    pub async fn _from_sibling_companies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let lines_value: Value = p.get("lines", Value::Bool(false))?;
        p.done()?;
        let lines = recs.model("account.move.line").browse(ids_of_value(&lines_value));
        let companies = lines.recs("company_id").await?;
        if companies.len() <= 1 {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let roots = companies.recs("root_id").await?;
        Ok(Ret::Value(Value::from(!companies.contains(&roots)?)))
    }
}

odoo_orm::method! {
    /// `_get_batches(self)` (account_payment_register.py:410): the serialized
    /// `self.batches or []`. The callers browse the lines with the shared
    /// prefetch (see `batches_of_value`), the port's equivalent of the
    /// `with_prefetch` the Python method applies.
    pub async fn _get_batches(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let batches = recs.get("batches").await?;
        Ok(Ret::Value(if batches.is_truthy() { batches } else { Value::Array(Vec::new()) }))
    }
}

odoo_orm::method! {
    /// `_get_batch_account(self, batch_result)` (account_payment_register.py:1415):
    /// get the batch bank account.
    pub async fn _get_batch_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_value: Value = p.get("batch_result", Value::Bool(false))?;
        p.done()?;
        let batch = one_batch(recs, &batch_value)?;
        let partner_bank_id = pv(&batch.payment_values, "partner_bank_id");
        let journal = recs.recs("journal_id").await?;
        let available_partner_banks = ret_records(
            recs.call(
                "_get_batch_available_partner_banks",
                &[batch_value.clone(), rec_ids_value_of(&journal)?],
                &Object::new(),
            )
            .await?,
            "_get_batch_available_partner_banks",
        )?;
        // partner_bank_id and partner_bank_id in available_partner_banks.ids
        let in_available = partner_bank_id.is_truthy()
            && available_partner_banks.ids().iter().any(|id| id.to_value().py_eq(&partner_bank_id));
        if in_available {
            Ok(Ret::Records(recs.model("res.partner.bank").browse(ids_of_value(&partner_bank_id))))
        } else {
            Ok(Ret::Records(available_partner_banks.slice(0, Some(1))))
        }
    }
}

odoo_orm::method! {
    /// `_get_next_payment_date_in_context(self)` (account_payment_register.py:1382):
    /// the `next_payment_date` leaf of the `active_domain` context key, if any.
    pub async fn _get_next_payment_date_in_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if let Some(active_domain) = recs.env().context().get("active_domain").filter(|v| v.is_truthy()) {
            for domain_elem in active_domain.as_slice().unwrap_or(&Vec::new()) {
                let Some(parts) = domain_elem.as_slice() else { continue };
                if parts.len() == 3
                    && parts.first().and_then(Value::as_str) == Some("next_payment_date")
                    && parts[2].as_str().is_some()
                {
                    let date = date_to_date(&parts[2])?
                        .ok_or_else(|| OdooError::internal("a non-falsy date string must parse"))?;
                    return Ok(Ret::Value(Value::Date(date)));
                }
            }
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}
