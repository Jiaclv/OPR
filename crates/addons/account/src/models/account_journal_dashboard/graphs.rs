//! The dashboard graphs of `odoo/addons/account/models/account_journal_dashboard.py`
//! lines 445-595: `_graph_title_and_key`, `_get_bank_cash_graph_data` and
//! `_get_sale_purchase_graph_data`
//! (unit account-mdl-account_journal_dashboard).

use std::collections::HashMap;

use chrono::{NaiveDate, NaiveDateTime};
use odoo::prelude::*;
use odoo_orm::fields_temporal::{add, date_context_today, start_of};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::date_utils::RelativeDelta;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::helpers::{
    babel_format_date, call_value, db_id, get_lang, group_by_journal, grouped_rows, id_value,
};

// ---------------------------------------------------------------------------
// `_graph_title_and_key` (account_journal_dashboard.py:445-453)
// ---------------------------------------------------------------------------

/// `_graph_title_and_key(self)`: the `(title, key)` of the journal's graph.
/// Python returns `None` for the other journal types (the callers then fail to
/// unpack it); the port reads that back as an internal error.
async fn graph_title_and_key(journal: &Records) -> OdooResult<(Value, Value)> {
    let value = match journal.call("_graph_title_and_key", &[], &Object::new()).await? {
        Ret::Value(value) => value,
        _ => Value::Null,
    };
    let items = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("cannot unpack a non-sequence _graph_title_and_key() result"))?;
    Ok((
        items.first().cloned().unwrap_or(Value::Bool(false)),
        items.get(1).cloned().unwrap_or(Value::Bool(false)),
    ))
}

method! {
    /// `_graph_title_and_key(self)`: the label and legend of the graph.
    pub(crate) async fn _graph_title_and_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let journal_type = recs.get("type").await?.to_string();
        let key = match journal_type.as_str() {
            "sale" | "purchase" => "Total",
            "cash" => "Cash: Balance",
            "bank" => "Bank: Balance",
            "credit" => "Credit Card: Balance",
            // Python falls through every branch and returns None
            _ => return Ok(Ret::None),
        };
        Ok(Ret::Value(v!(["", key])))
    }
}

// ---------------------------------------------------------------------------
// `_get_bank_cash_graph_data` (account_journal_dashboard.py:455-517)
// ---------------------------------------------------------------------------

/// `build_graph_data(date, amount, currency)` (account_journal_dashboard.py:457):
/// one graph point; the date is displayed in the locale format.
async fn build_graph_data(
    date: NaiveDate,
    amount: f64,
    currency: &Records,
    locale: &str,
) -> OdooResult<Value> {
    let name = babel_format_date(date, "d LLLL Y", locale);
    let short_name = babel_format_date(date, "d MMM", locale);
    let rounded = call_value(currency, "round", &[Value::from(amount)], &Object::new()).await?;
    Ok(v!({
        "x": short_name,
        "y": rounded,
        "name": name,
    }))
}

method! {
    /// `_get_bank_cash_graph_data(self)`: computes the data used to display
    /// the graph for bank and cash journals in the accounting dashboard.
    pub(crate) async fn _get_bank_cash_graph_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let today: NaiveDateTime = chrono::Local::now().naive_local(); // datetime.today()
        let today_date = today.date();
        let last_month = today - chrono::Duration::days(30);
        let lang = get_lang(recs).await?;
        let locale = lang.code;

        let query = r#"
            SELECT move.journal_id,
                   move.date,
                   SUM(st_line.amount) AS amount
              FROM account_bank_statement_line st_line
              JOIN account_move move ON move.id = st_line.move_id
             WHERE move.journal_id = ANY(%s)
               AND move.date > %s
               AND move.company_id = ANY(%s)
          GROUP BY move.date, move.journal_id
          ORDER BY move.date DESC
        "#;
        let sql = SQL::format(
            query,
            [
                SqlArg::Value(super::helpers::ids_param(recs)?),
                SqlArg::Value(Value::from(last_month)),
                SqlArg::Value(Value::from_vec(recs.env().companies().await?.int_ids()?)),
            ],
        )?;
        let cr = recs.env().cr();
        cr.execute_sql(&sql).await?;
        let query_result = group_by_journal(cr.dictfetchall().await?);

        // color = '#875A7B' if 'e' in version else '#7c7bad'
        let color = if odoo::release::VERSION.contains('e') { "#875A7B" } else { "#7c7bad" };

        let mut result = Object::new();
        for journal in recs.iter() {
            let journal_id = db_id(&journal.id()?)?;
            let (graph_title, mut graph_key) = graph_title_and_key(&journal).await?;

            // User may have read access on the journal but not on the company
            let mut currency = journal.recs("currency_id").await?;
            if currency.is_empty() {
                let company = journal.recs("company_id").await?;
                let currency_id = company.sudo(true).get("currency_id").await?.to_id();
                currency = recs
                    .model("res.currency")
                    .browse(currency_id.map(Id::Db).map(|id| vec![id]).unwrap_or_default());
            }
            let journal_result = grouped_rows(&query_result, journal_id);

            let is_sample_data = journal_result.is_empty()
                && !journal.get("has_statement_lines").await?.is_truthy();

            let mut data: Vec<Value> = Vec::new();
            if is_sample_data {
                // for i in range(30, 0, -5): 30, 25, 20, 15, 10, 5
                for i in [30i64, 25, 20, 15, 10, 5] {
                    let current_date = today_date - chrono::Duration::days(i);
                    data.push(
                        build_graph_data(current_date, super::helpers::randint(-5, 15) as f64, &currency, &locale)
                            .await?,
                    );
                    graph_key = Value::from("Sample data");
                }
            } else {
                let last_balance = journal.get("current_statement_balance").await?.as_f64().unwrap_or(0.0);
                // Make sure the last point in the graph is at least today or a future date
                let first_row_date = journal_result
                    .first()
                    .and_then(|row| row.get("date"))
                    .and_then(Value::as_date);
                if first_row_date.is_none() || first_row_date.is_some_and(|d| d < today_date) {
                    data.push(build_graph_data(today_date, last_balance, &currency, &locale).await?);
                }
                let mut date = today_date;
                let mut amount = last_balance;
                // then we subtract the total amount of bank statement lines per day
                // to get the previous points (graph is drawn backward)
                for val in &journal_result {
                    let row_date = val.get("date").and_then(Value::as_date).unwrap_or(date);
                    date = row_date;
                    let point = build_graph_data(date, amount, &currency, &locale).await?;
                    data.insert(0, point);
                    amount -= val.get("amount").and_then(Value::as_f64).unwrap_or(0.0);
                }

                // make sure the graph starts 1 month ago
                if date.format("%Y-%m-%d").to_string() != last_month.format("%Y-%m-%d").to_string() {
                    let point = build_graph_data(last_month.date(), amount, &currency, &locale).await?;
                    data.insert(0, point);
                }
            }

            result.insert(
                journal_id.to_string(),
                Value::from_vec([v!({
                    "values": Value::from_vec(data),
                    "title": graph_title,
                    "key": graph_key,
                    "area": true,
                    "color": color,
                    "is_sample_data": is_sample_data,
                })]),
            );
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

// ---------------------------------------------------------------------------
// `_get_sale_purchase_graph_data` (account_journal_dashboard.py:519-595)
// ---------------------------------------------------------------------------

method! {
    /// `_get_sale_purchase_graph_data(self)`: the monthly totals of the posted
    /// invoices of the sale and purchase journals, for the last 13 months.
    pub(crate) async fn _get_sale_purchase_graph_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let today = date_context_today(recs, None).await?;
        let start_month = start_of(add(today, RelativeDelta::months(-12))?, "month")?;
        let end_month = add(start_of(today, "month")?, RelativeDelta::months(1))?;
        let lang = get_lang(recs).await?;
        let locale = lang.code;
        let mut months: Vec<NaiveDate> = Vec::with_capacity(13);
        for i in 0..13 {
            months.push(add(start_month, RelativeDelta::months(i))?);
        }

        let sql = SQL::format_named(
            r#"
            SELECT move.journal_id,
                   move.company_id,
                   move.currency_id,
                   date_trunc('month', move.invoice_date)::date AS invoice_month,
                   COALESCE(SUM(move.amount_total_signed), 0) AS total_amount_company,
                   COALESCE(SUM(
                       (CASE WHEN move.move_type = 'in_invoice' THEN -1 ELSE 1 END)
                       * move.amount_total
                   ), 0) AS total_amount
              FROM account_move move
             WHERE move.journal_id = ANY(%(journal_ids)s)
               AND move.state = 'posted'
               AND move.move_type IN ('out_invoice', 'in_invoice')
               AND move.invoice_date >= %(start_month)s
               AND move.invoice_date < %(end_month)s
               AND move.company_id = ANY(%(company_ids)s)
          GROUP BY move.journal_id, move.company_id, move.currency_id, invoice_month
        "#,
            &vals! {
                "journal_ids": super::helpers::ids_param(recs)?,
                "company_ids": Value::from_vec(recs.env().companies().await?.int_ids()?),
                "start_month": Value::Date(start_month),
                "end_month": Value::Date(end_month),
            },
        )?;
        let cr = recs.env().cr();
        cr.execute_sql(&sql).await?;

        // query_results = defaultdict(lambda: defaultdict(list))
        let mut query_results: HashMap<i64, HashMap<NaiveDate, Vec<Object>>> = HashMap::new();
        for row in cr.dictfetchall().await? {
            let journal_id = row.get("journal_id").and_then(Value::as_i64).unwrap_or(0);
            let invoice_month = row
                .get("invoice_month")
                .and_then(Value::as_date)
                .unwrap_or(NaiveDate::MIN);
            query_results
                .entry(journal_id)
                .or_default()
                .entry(invoice_month)
                .or_default()
                .push(row);
        }

        let res_currency = recs.model("res.currency");
        let mut result = Object::new();
        for journal in recs.iter() {
            let journal_id = db_id(&journal.id()?)?;
            // User may have read access on the journal but not on the company
            let company_sudo = journal.recs("company_id").await?.sudo(true);
            let company_currency = company_sudo.recs("currency_id").await?;
            let mut currency = journal.recs("currency_id").await?;
            if currency.is_empty() {
                currency = company_currency.clone();
            }
            let (graph_title, graph_key) = graph_title_and_key(&journal).await?;
            let sign: f64 = if journal.get("type").await?.as_str() == Some("sale") { 1.0 } else { -1.0 };
            let empty: HashMap<NaiveDate, Vec<Object>> = HashMap::new();
            let journal_data = query_results.get(&journal_id).unwrap_or(&empty);

            let labels: Vec<Value> = months
                .iter()
                .map(|month| Value::from(babel_format_date(*month, "MMM", &locale)))
                .collect();
            let mut values: Vec<Value> = Vec::with_capacity(months.len());

            for month in &months {
                let mut total_amount = 0.0f64;
                for row in journal_data.get(month).cloned().unwrap_or_default() {
                    let same_currency = currency.ids() == company_currency.ids();
                    if same_currency {
                        total_amount += row
                            .get("total_amount_company")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0);
                    } else {
                        // document_currency = ResCurrency.browse(row['currency_id'])
                        let document_currency = res_currency
                            .browse(row.get("currency_id").and_then(Value::as_i64).map(Id::Db).map(|id| vec![id]).unwrap_or_default());
                        // total_amount += document_currency._convert(
                        //     row['total_amount'] or 0.0, currency, company_sudo, today)
                        let amount = row.get("total_amount").and_then(Value::as_f64).unwrap_or(0.0);
                        let converted = call_value(
                            &document_currency,
                            "_convert",
                            &[
                                Value::from(amount),
                                id_value(&currency)?,
                                id_value(&company_sudo)?,
                                Value::Date(today),
                            ],
                            &Object::new(),
                        )
                        .await?;
                        total_amount += converted.as_f64().unwrap_or(0.0);
                    }
                }
                let rounded = call_value(&currency, "round", &[Value::from(sign * total_amount)], &Object::new())
                    .await?;
                values.push(rounded);
            }

            result.insert(
                journal_id.to_string(),
                Value::from_vec([v!({
                    "type": "monthly_total",
                    "labels": Value::from_vec(labels),
                    "values": Value::from_vec(values),
                    "title": graph_title,
                    "key": graph_key,
                })]),
            );
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}
