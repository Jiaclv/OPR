//! The consolidation / cumulated-balance / residual computes of
//! `AccountMoveLine`
//! (`odoo/addons/account/models/account_move_line.py` lines 955-1219).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use odoo::prelude::*;

use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldArgs, SelectionSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{call_value, origin_id_of};

method! {
    /// `_compute_consolidation_rate(self)` (account_move_line.py:955),
    /// `@api.depends_context('allowed_company_ids', 'currency_translation', 'date_from',
    ///  'date_to', 'cta_date_to')`.
    pub async fn _compute_consolidation_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `line2rate = {}`
        let mut line2rate: HashMap<i64, Vec<Value>> = HashMap::new();
        let companies = recs.env().companies().await?;
        if companies.recs("currency_id").await?.len() > 1 {
            let ids = Value::from_vec(
                recs.ids().iter().filter_map(Id::as_i64).map(Value::Int).collect::<Vec<_>>(),
            );
            let domain = Domain::new(&v!([v!(["id", "in", ids.clone()])]))?;
            let query = recs._search(&domain, 0, None, None, true, false).await?;
            let sql = query.select(&[
                query.table().id()?,
                query.table().get_field_sql("consolidation_rate").await?,
                query.table().get_field_sql("consolidation_debit").await?,
                query.table().get_field_sql("consolidation_credit").await?,
                query.table().get_field_sql("consolidation_balance").await?,
            ])?;
            let rows = recs.env().execute_query(&sql).await?;
            for row in rows {
                // Python: `{aml_id: values for aml_id, *values in ...}`
                let aml_id = row
                    .first()
                    .and_then(Value::as_i64)
                    .ok_or_else(|| OdooError::internal("the consolidation query did not return a line id"))?;
                line2rate.insert(aml_id, row[1..].to_vec());
            }
        }
        for aml in recs.iter() {
            // Python: `line2rate.get(aml._origin.id, (1, aml.debit, aml.credit, aml.balance))`
            let origin_id = origin_id_of(&aml);
            let (rate, debit, credit, balance) = match origin_id.and_then(|id| line2rate.get(&id)) {
                Some(values) if values.len() == 4 => (
                    values[0].clone(),
                    values[1].clone(),
                    values[2].clone(),
                    values[3].clone(),
                ),
                _ => (
                    Value::from(1),
                    aml.get("debit").await?,
                    aml.get("credit").await?,
                    aml.get("balance").await?,
                ),
            };
            aml.set("consolidation_rate", rate).await?;
            aml.set("consolidation_debit", debit).await?;
            aml.set("consolidation_credit", credit).await?;
            aml.set("consolidation_balance", balance).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_cumulated_balance(self)` (account_move_line.py:975),
    /// `@api.depends_context('order_cumulated_balance', 'domain_cumulated_balance')`.
    ///
    /// Compute the cumulated balance for each line in a list view.
    ///
    /// This is limited to:
    /// - only the view with the specific ordering of `date desc, move_name desc, id`
    /// - a domain containing an account, and a few more conditions
    /// - an account not shared by multiples companies with different currencies
    ///
    /// We put those limits in place for the sake of simplicity, and because such
    /// computation is pretty heavy, as it can require to sum every move lines of
    /// an account.
    ///
    /// If the field is in the view and one of those conditions is not met, the
    /// cumulated balance will not be computed and will be displayed as 0. This is
    /// expected and a limitation since parsing domains, consolidating and
    /// reordering are making this too complex and expensive to compute.
    pub async fn _compute_cumulated_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `order = self.env.context.get('order_cumulated_balance')`
        let order = recs.env().context().get("order_cumulated_balance");
        let order_str = order.and_then(Value::as_str);
        // Python: `domain = Domain(self.env.context.get('domain_cumulated_balance') or [])
        //          .optimize_full(self)`
        let domain_value = recs
            .env()
            .context()
            .get("domain_cumulated_balance")
            .cloned()
            .unwrap_or_else(|| v!([]));
        let domain = Domain::new(&domain_value)?.optimize_full(recs, None).await?;
        let display_types = display_type_values(recs);
        let legacy = domain.iter_legacy();
        let (account_id, parent_state_domain) =
            get_domain_information(&legacy, &display_types);
        // Python: `if order != 'date desc, move_name desc, id' or not account_id or not self:`
        if order_str != Some("date desc, move_name desc, id")
            || account_id.is_none()
            || recs.is_empty()
        {
            // Using a different order invalidates the cumulated balance as it means we are not
            // summing by date, which means the cumulated balances of different fiscal years
            // would be mixed together.
            recs.set("cumulated_balance", Value::from(0)).await?;
            return Ok(Ret::None);
        }
        let account_id = account_id.expect("checked above");

        let account = recs.model("account.account").browse(vec![Id::Db(account_id)]);
        // Python: `if len(set(account.company_ids.mapped('currency_id'))) != 1:` — the
        // mapped recordset carries distinct ids already.
        if account.recs("company_ids").await?.recs("currency_id").await?.len() != 1 {
            // If the account is shared between multiple companies with different currencies,
            // the balance won't make sense as we would be consolidating amounts in different
            // currencies. This is a problem since the amounts would need to be converted and
            // we dont know the conversion rate to use. As using the latest one available
            // could be wrong for older entries.
            recs.set("cumulated_balance", Value::from(0)).await?;
            return Ok(Ret::None);
        }

        let order_text = order_str.expect("checked above");
        let minimum_record = recs.sorted(Some(order_text), false).await?.at(-1)?;
        let first_company = account.recs("company_ids").await?.at(0)?;
        let mut fy_dates: Option<Value> = None;
        if !account.get("include_initial_balance").await?.is_truthy() {
            fy_dates = Some(call_value(
                first_company
                    .call("compute_fiscalyear_dates", &[minimum_record.get("date").await?], &Object::new())
                    .await?,
            ));
        }

        let min_date = minimum_record.get("date").await?;
        let min_move_name = minimum_record.get("move_name").await?;
        let min_id = minimum_record.ids().first().and_then(Id::as_i64).unwrap_or(0);
        // Python: the `domain=` list of `_read_group`, with the parent-state filters
        // and the fiscal-year lower bound in the middle.
        let mut domain_items = vec![Value::from_vec(vec![
            v!("account_id"),
            v!("="),
            Value::Int(account_id),
        ])];
        domain_items.extend(parent_state_domain.iter().cloned());
        if let Some(fy_dates) = &fy_dates {
            domain_items.push(Value::from_vec(vec![
                v!("move_id.date"),
                v!(">="),
                fy_dates.get("date_from").cloned().unwrap_or(Value::Bool(false)),
            ]));
        }
        domain_items.push(v!("|"));
        domain_items.push(Value::from_vec(vec![v!("date"), v!("<"), min_date.clone()]));
        domain_items.push(v!("&"));
        domain_items.push(Value::from_vec(vec![v!("date"), v!("="), min_date.clone()]));
        domain_items.push(v!("|"));
        domain_items.push(Value::from_vec(vec![v!("move_name"), v!("<"), min_move_name.clone()]));
        domain_items.push(v!("&"));
        domain_items.push(Value::from_vec(vec![v!("move_name"), v!("="), min_move_name.clone()]));
        domain_items.push(Value::from_vec(vec![v!("id"), v!(">"), Value::Int(min_id)]));
        let rows = recs
            ._read_group(
                &Value::from_vec(domain_items),
                &[],
                &["balance:sum".to_string()],
                &[],
                0,
                None,
                None,
            )
            .await?;
        // Python: `...[0][0] or 0.0`
        let mut initial_balance = rows
            .first()
            .and_then(Value::as_slice)
            .and_then(|row| row.first())
            .and_then(Value::as_f64)
            .unwrap_or(0.0);

        for id in recs.ids().iter().rev() {
            let record = recs.browse(vec![id.clone()]);
            let date = record.get("date").await?;
            // Python: `if fy_dates and record.date > fy_dates['date_to']:`
            let past_fiscal_year = match &fy_dates {
                Some(fy_dates) => {
                    let date_to = fy_dates.get("date_to").cloned().unwrap_or(Value::Bool(false));
                    date.py_cmp(&date_to) == Some(Ordering::Greater)
                }
                None => false,
            };
            if past_fiscal_year {
                initial_balance = 0.0;
                fy_dates = Some(call_value(
                    first_company
                        .call("compute_fiscalyear_dates", &[date.clone()], &Object::new())
                        .await?,
                ));
            }
            let balance = record.get("balance").await?.as_f64().unwrap_or(0.0);
            initial_balance += balance;
            record.set("cumulated_balance", Value::from(initial_balance)).await?;
        }
        Ok(Ret::None)
    }
}

/// The static selection values of the `display_type` field (Python reads
/// `self.env['account.move.line']._fields['display_type']._selection`).
fn display_type_values(recs: &Records) -> Vec<String> {
    let Ok(field) = recs.class().get_field("display_type") else {
        return Vec::new();
    };
    match &field.args {
        FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } => {
            pairs.iter().map(|(value, _)| value.clone()).collect()
        }
        _ => Vec::new(),
    }
}

/// The `_get_domain_information(domain)` closure of `_compute_cumulated_balance`
/// (account_move_line.py:990): scan the (already optimized) domain, in its
/// legacy list form, for the single account filter and the parent-state
/// filters; anything else invalidates the computation.
///
/// Returns `(account_id, parent_state_domain)` — `(None, [])` when the domain
/// carries anything else.
pub(crate) fn get_domain_information(domain: &[Value], display_types: &[String]) -> (Option<i64>, Vec<Value>) {
    let allowed_display_types: HashSet<&str> =
        HashSet::from(["line_section", "line_subsection", "line_note"]);
    let mut account_id: Option<i64> = None;
    let mut parent_state_domain: Vec<Value> = Vec::new();
    for domain_element in domain {
        let leaf = domain_element.as_slice().filter(|items| items.len() == 3);
        if let Some(items) = leaf {
            let field = items[0].as_str().unwrap_or_default();
            let operator = items[1].as_str().unwrap_or_default();
            let value = &items[2];
            // If a single account_id is specified
            if field == "account_id"
                && operator == "="
                && (account_id.is_none() || account_id == value.as_i64())
            {
                account_id = value.as_i64();
                continue;
            }
            // If a single account_id is specified in a list/tuple
            let value_list = value.as_slice();
            if field == "account_id"
                && operator == "in"
                && value_list.map(|values| values.len() == 1).unwrap_or(false)
                && (account_id.is_none()
                    || account_id == value_list.and_then(|values| values[0].as_i64()))
            {
                account_id = value_list.and_then(|values| values[0].as_i64());
                continue;
            }
            // If a parent_state filter is specified
            if field == "parent_state" {
                parent_state_domain.push(domain_element.clone());
                continue;
            }
            // Ignore date and display_type filters as they do not impact the
            // cumulated balance
            if field == "date" && matches!(operator, ">=" | "<=" | "=" | ">" | "<") {
                continue;
            }
            if field == "display_type" {
                if let Some(values) = value_list {
                    let value_set: HashSet<&str> =
                        values.iter().filter_map(Value::as_str).collect();
                    let keep = match operator {
                        // Python: `len(set(value) - allowed_display_types) == 0`
                        "not in" => value_set.iter().all(|v| allowed_display_types.contains(v)),
                        // Python:
                        // `len(set(value) - (display_types - allowed_display_types)) == 0`
                        "in" => value_set.iter().all(|v| {
                            display_types.iter().any(|d| d == v) && !allowed_display_types.contains(v)
                        }),
                        _ => false,
                    };
                    if keep {
                        continue;
                    }
                }
            }
        } else if domain_element.as_str() == Some("&") {
            // Ignore AND operators
            continue;
        }
        // If anything else than the above is found, we invalidate the domain and dont
        // calculate the cumulated balance. some valid condition might be ignored, but
        // there's no way to easily handle it here as the domain can be modified by the
        // user. And if the user filter the records to display too much, the cumulated
        // balance will be wrong.
        return (None, Vec::new());
    }
    (account_id, parent_state_domain)
}

method! {
    /// `_search_open_on_date(self, operator, value)` (account_move_line.py:1088).
    pub async fn _search_open_on_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _operator: String = p.get("operator", String::new())?;
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_compute_residual_at_date(self)` (account_move_line.py:1145),
    /// `@api.depends_context('recon_limit')`.
    pub async fn _compute_residual_at_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ids = Value::from_vec(
            recs.ids().iter().filter_map(Id::as_i64).map(Value::Int).collect::<Vec<_>>(),
        );
        let domain = Domain::new(&v!([v!(["id", "in", ids.clone()])]))?;
        let query = recs._search(&domain, 0, None, None, true, false).await?;
        let sql = query.select(&[
            query.table().id()?,
            query.table().get_field_sql("residual_at_date").await?,
            query.table().get_field_sql("residual_currency_at_date").await?,
        ])?;
        let rows = recs.env().execute_query(&sql).await?;
        // Python: `residuals_at_date = {line_id: (residual_at_date, residual_currency_at_date) ...}`
        let mut residuals_at_date: HashMap<i64, (Value, Value)> = HashMap::new();
        for row in rows {
            let line_id = row
                .first()
                .and_then(Value::as_i64)
                .ok_or_else(|| OdooError::internal("the residual query did not return a line id"))?;
            residuals_at_date.insert(
                line_id,
                (
                    row.get(1).cloned().unwrap_or(Value::Bool(false)),
                    row.get(2).cloned().unwrap_or(Value::Bool(false)),
                ),
            );
        }
        for aml in recs.iter() {
            // Python: `residuals_at_date.get(aml.id, (0.0, 0.0))`
            let aml_id = aml.ids().first().and_then(Id::as_i64);
            let (residual_at_date, residual_currency_at_date) = aml_id
                .and_then(|id| residuals_at_date.get(&id))
                .map(|(a, b)| (a.clone(), b.clone()))
                .unwrap_or((Value::from(0.0), Value::from(0.0)));
            aml.set("residual_at_date", residual_at_date).await?;
            aml.set("residual_currency_at_date", residual_currency_at_date).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_amount_residual(self)` (account_move_line.py:1162),
    /// `@api.depends('debit', 'credit', 'amount_currency', 'account_id', 'currency_id',
    ///  'company_id', 'matched_debit_ids', 'matched_credit_ids')`.
    ///
    /// Computes the residual amount of a move line from a reconcilable account in the
    /// company currency and the line's currency.
    /// This amount will be 0 for fully reconciled lines, the original line amount
    /// for unreconciled lines, and something in-between for partially reconciled lines.
    pub async fn _compute_amount_residual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Run the residual amount computation on all lines stored in the db. By
        // using _origin, new records (with a NewId) are excluded and the
        // computation works automagically for virtual onchange records as well.
        let stored_lines = recs.origin();

        let mut amounts_map: HashMap<(i64, String), (f64, f64)> = HashMap::new();
        if !stored_lines.is_empty() {
            recs.model("account.partial.reconcile").flush_model(None).await?;
            recs.model("res.currency").flush_model(Some(&["decimal_places"])).await?;

            // Python: `aml_ids = tuple(stored_lines.ids)`
            let aml_ids = Value::Tuple(
                stored_lines.ids().iter().filter_map(Id::as_i64).map(Value::Int).collect(),
            );
            let cr = recs.env().cr();
            cr.execute(
                r#"
                SELECT
                    part.debit_move_id AS line_id,
                    'debit' AS flag,
                    COALESCE(SUM(part.amount), 0.0) AS amount,
                    ROUND(SUM(part.debit_amount_currency), curr.decimal_places) AS amount_currency
                FROM account_partial_reconcile part
                JOIN res_currency curr ON curr.id = part.debit_currency_id
                WHERE part.debit_move_id IN %s
                GROUP BY part.debit_move_id, curr.decimal_places
                UNION ALL
                SELECT
                    part.credit_move_id AS line_id,
                    'credit' AS flag,
                    COALESCE(SUM(part.amount), 0.0) AS amount,
                    ROUND(SUM(part.credit_amount_currency), curr.decimal_places) AS amount_currency
                FROM account_partial_reconcile part
                JOIN res_currency curr ON curr.id = part.credit_currency_id
                WHERE part.credit_move_id IN %s
                GROUP BY part.credit_move_id, curr.decimal_places
            "#,
                &[aml_ids.clone(), aml_ids],
            )
            .await?;
            for row in cr.fetchall().await? {
                let line_id = row
                    .first()
                    .and_then(Value::as_i64)
                    .ok_or_else(|| OdooError::internal("the residual query did not return a line id"))?;
                let flag = row
                    .get(1)
                    .and_then(Value::as_str)
                    .ok_or_else(|| OdooError::internal("the residual query did not return a flag"))?;
                let amount = row.get(2).and_then(Value::as_f64).unwrap_or(0.0);
                let amount_currency = row.get(3).and_then(Value::as_f64).unwrap_or(0.0);
                amounts_map.insert((line_id, flag.to_string()), (amount, amount_currency));
            }
        }

        for line in recs.iter() {
            // Since this part could be call on 'new' records, 'company_currency_id'/'currency_id'
            // could be not set.
            let company_currency = line.recs("company_currency_id").await?;
            let comp_curr = if company_currency.is_empty() {
                recs.env().company().await?.recs("currency_id").await?
            } else {
                company_currency
            };
            let line_currency = line.recs("currency_id").await?;
            let foreign_curr = if line_currency.is_empty() { comp_curr.clone() } else { line_currency };

            // Retrieve the amounts in both foreign/company currencies. If the record is 'new',
            // the amounts_map is empty.
            let origin_id = origin_id_of(&line);
            let (debit_amount, debit_amount_currency) = origin_id
                .and_then(|id| amounts_map.get(&(id, "debit".to_string())))
                .copied()
                .unwrap_or((0.0, 0.0));
            let (credit_amount, credit_amount_currency) = origin_id
                .and_then(|id| amounts_map.get(&(id, "credit".to_string())))
                .copied()
                .unwrap_or((0.0, 0.0));

            // Subtract the values from the account.partial.reconcile to compute the residual amounts.
            let balance = line.get("balance").await?.as_f64().unwrap_or(0.0);
            let amount_currency = line.get("amount_currency").await?.as_f64().unwrap_or(0.0);
            let amount_residual = call_value(
                comp_curr
                    .call("round", &[Value::from(balance - debit_amount + credit_amount)], &Object::new())
                    .await?,
            );
            let amount_residual_currency = call_value(
                foreign_curr
                    .call(
                        "round",
                        &[Value::from(amount_currency - debit_amount_currency + credit_amount_currency)],
                        &Object::new(),
                    )
                    .await?,
            );
            line.set("amount_residual", amount_residual.clone()).await?;
            line.set("amount_residual_currency", amount_residual_currency.clone()).await?;
            // Python: `comp_curr.is_zero(...) and foreign_curr.is_zero(...)`
            let is_zero_comp = call_value(
                comp_curr.call("is_zero", &[amount_residual], &Object::new()).await?,
            )
            .is_truthy();
            let is_zero_foreign = call_value(
                foreign_curr
                    .call("is_zero", &[amount_residual_currency], &Object::new())
                    .await?,
            )
            .is_truthy();
            line.set("reconciled", Value::from(is_zero_comp && is_zero_foreign)).await?;
        }
        Ok(Ret::None)
    }
}
