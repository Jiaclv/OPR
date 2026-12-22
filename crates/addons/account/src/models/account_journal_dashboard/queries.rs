//! The SQL query builders and the balance helpers of
//! `odoo/addons/account/models/account_journal_dashboard.py` lines 916-1113:
//! `_get_bills_field_list`, `_get_draft_sales_purchases_query`,
//! `_get_to_pay_select`, `_get_open_sale_purchase_query`,
//! `_get_to_check_payment_query`, `_count_results_and_sum_amounts`,
//! `_get_onboarding_action_data`,
//! `_get_journal_dashboard_bank_running_balance`, `_get_direct_bank_payments`
//! and `_get_journal_dashboard_outstanding_payments`
//! (unit account-mdl-account_journal_dashboard).
//!
//! The methods returning a `Query` / `SQL` are also registered on the model
//! (the Python class carries them); their registered form returns the SQL
//! *code*, because a `Query` cannot travel through a `Ret` (the pattern of the
//! ORM's own `_search` — see models_search.rs). The internal callers use the
//! typed functions.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::helpers::{call_object, call_value, db_id, group_by_journal, grouped_rows, id_value, rec_ids_value};
use super::kpis::count_and_sum;

// ---------------------------------------------------------------------------
// `_get_bills_field_list` (account_journal_dashboard.py:916-926)
// ---------------------------------------------------------------------------

/// `_get_bills_field_list()`: the SELECT expressions of the draft
/// sale/purchase bills query (an `@api.model`).
pub(crate) fn bills_field_list() -> OdooResult<Vec<SQL>> {
    Ok(vec![
        SQL::new("account_move.journal_id")?,
        SQL::new("(CASE WHEN account_move.move_type IN ('out_refund', 'in_refund') THEN -1 ELSE 1 END) * account_move.amount_total AS amount_total")?,
        SQL::new("(CASE WHEN account_move.move_type IN ('in_invoice', 'in_refund', 'in_receipt') THEN -1 ELSE 1 END) * account_move.amount_total_signed AS amount_total_company")?,
        SQL::new("account_move.currency_id AS currency")?,
        SQL::new("account_move.move_type")?,
        SQL::new("account_move.invoice_date")?,
        SQL::new("account_move.company_id")?,
    ])
}

method! {
    /// `_get_bills_field_list(self)` (an `@api.model`): the registered form
    /// returns the SQL codes (a `SQL` cannot travel through a `Ret`).
    pub(crate) async fn _get_bills_field_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let fields = bills_field_list()?;
        Ok(Ret::Value(Value::from_vec(
            fields.into_iter().map(|field| Value::from(field.sql_tuple().0)).collect::<Vec<_>>(),
        )))
    }
}

// ---------------------------------------------------------------------------
// `_get_draft_sales_purchases_query` (account_journal_dashboard.py:928-934)
// ---------------------------------------------------------------------------

/// `_get_draft_sales_purchases_query(self)`: the query of the draft
/// sale/purchase bills.
pub(crate) async fn draft_sales_purchases_query(recs: &Records) -> OdooResult<Query> {
    let invoice_types = call_value(
        &recs.model("account.move"),
        "get_invoice_types",
        &[],
        &vals! {"include_receipts": true},
    )
    .await?;
    let company_domain = call_value(
        &recs.model("account.move"),
        "_check_company_domain",
        &[rec_ids_value(&recs.env().companies().await?)?],
        &Object::new(),
    )
    .await?;
    let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
    domain_items.push(v!(["journal_id", "in", super::helpers::ids_param(recs)?]));
    domain_items.push(v!(["state", "=", "draft"]));
    domain_items.push(v!(["move_type", "in", invoice_types]));
    recs.model("account.move")
        ._search(&Domain::new(&Value::from_vec(domain_items))?, 0, None, None, true, true)
        .await
}

method! {
    /// `_get_draft_sales_purchases_query(self)`: the registered form returns
    /// the SQL code of the query.
    pub(crate) async fn _get_draft_sales_purchases_query(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let query = draft_sales_purchases_query(recs).await?;
        Ok(Ret::Value(Value::from(query.select(&[])?.sql_tuple().0)))
    }
}

// ---------------------------------------------------------------------------
// `_get_to_pay_select` (account_journal_dashboard.py:936-937)
// ---------------------------------------------------------------------------

/// `_get_to_pay_select(self)`: the last SELECT expression of the open
/// sale/purchase query.
pub(crate) fn to_pay_select() -> OdooResult<SQL> {
    SQL::new("TRUE AS to_pay")
}

method! {
    /// `_get_to_pay_select(self)`: the registered form returns the SQL code.
    pub(crate) async fn _get_to_pay_select(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::from(to_pay_select()?.sql_tuple().0)))
    }
}

// ---------------------------------------------------------------------------
// `_get_open_sale_purchase_query` (account_journal_dashboard.py:939-961)
// ---------------------------------------------------------------------------

/// `_get_open_sale_purchase_query(self)`: the query of the open (posted,
/// unpaid) invoices of the sale and purchase journals, and its SELECT
/// expressions.
pub(crate) async fn open_sale_purchase_query(recs: &Records) -> OdooResult<(Query, Vec<SQL>)> {
    let sale_journals = recs
        .filtered(|journal| {
            Box::pin(async move { Ok(journal.get("type").await?.as_str() == Some("sale")) })
        })
        .await?;
    let purchase_journals = recs
        .filtered(|journal| {
            Box::pin(async move { Ok(journal.get("type").await?.as_str() == Some("purchase")) })
        })
        .await?;
    // assert not self.filtered(lambda journal: journal.type not in ('sale', 'purchase'))
    let others = recs
        .filtered(|journal| {
            Box::pin(async move {
                let journal_type = journal.get("type").await?.to_string();
                Ok(!matches!(journal_type.as_str(), "sale" | "purchase"))
            })
        })
        .await?;
    if !others.is_empty() {
        return Err(OdooError::internal(
            "AssertionError: only sale and purchase journals are expected here",
        ));
    }

    let invoice_types = call_value(
        &recs.model("account.move"),
        "get_invoice_types",
        &[],
        &vals! {"include_receipts": true},
    )
    .await?;
    let company_domain = call_value(
        &recs.model("account.move"),
        "_check_company_domain",
        &[rec_ids_value(&recs.env().companies().await?)?],
        &Object::new(),
    )
    .await?;
    let journal_ids = sale_journals.concat_one(&purchase_journals)?.int_ids()?;
    // Domain.AND([company_domain, ('journal_id', 'in', ids),
    //             ('payment_state', 'in', ('not_paid', 'partial')),
    //             ('state', '=', 'posted'), ('move_type', 'in', invoice_types)])
    let query = recs
        .model("account.move")
        ._search(
            &Domain::and_all([
                Domain::new(&company_domain)?,
                Domain::condition("journal_id", "in", CondValue::Value(Value::from_vec(
                    journal_ids.into_iter().map(Value::Int).collect::<Vec<_>>(),
                ))),
                Domain::condition(
                    "payment_state",
                    "in",
                    CondValue::Value(v!(["not_paid", "partial"])),
                ),
                Domain::condition("state", "=", CondValue::Value(Value::from("posted"))),
                Domain::condition("move_type", "in", CondValue::Value(invoice_types)),
            ]),
            0,
            None,
            None,
            true,
            true,
        )
        .await?;
    let selects = vec![
        SQL::new("journal_id")?,
        SQL::new("company_id")?,
        SQL::new("currency_id AS currency")?,
        SQL::format(
            "invoice_date_due < %s AS late",
            [SqlArg::Value(Value::Date(date_context_today(recs, None).await?))],
        )?,
        SQL::new("SUM(amount_residual_signed) AS amount_total_company")?,
        SQL::new("SUM((CASE WHEN move_type IN ('out_refund', 'in_invoice', 'in_receipt') THEN -1 ELSE 1 END) * amount_residual) AS amount_total")?,
        SQL::new("COUNT(*)")?,
        to_pay_select()?,
    ];
    Ok((query, selects))
}

method! {
    /// `_get_open_sale_purchase_query(self)`: the registered form returns
    /// `[sql_code, [select codes]]`.
    pub(crate) async fn _get_open_sale_purchase_query(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let (query, selects) = open_sale_purchase_query(recs).await?;
        Ok(Ret::Value(v!([
            Value::from(query.select(&[])?.sql_tuple().0),
            Value::from_vec(selects.into_iter().map(|select| Value::from(select.sql_tuple().0)).collect::<Vec<_>>()),
        ])))
    }
}

// ---------------------------------------------------------------------------
// `_get_to_check_payment_query` (account_journal_dashboard.py:963-980)
// ---------------------------------------------------------------------------

/// `_get_to_check_payment_query(self)`: the query of the posted moves under
/// review (to check) of the journals of ``self``, and its SELECT expressions.
pub(crate) async fn to_check_payment_query(recs: &Records) -> OdooResult<(Query, Vec<SQL>)> {
    let company_domain = call_value(
        &recs.model("account.move"),
        "_check_company_domain",
        &[rec_ids_value(&recs.env().companies().await?)?],
        &Object::new(),
    )
    .await?;
    let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
    domain_items.push(v!(["journal_id", "in", super::helpers::ids_param(recs)?]));
    domain_items.push(v!(["review_state", "in", v!(["todo", "anomaly"])]));
    domain_items.push(v!(["state", "=", "posted"]));
    let query = recs
        .model("account.move")
        ._search(&Domain::new(&Value::from_vec(domain_items))?, 0, None, None, true, true)
        .await?;
    let selects = vec![
        SQL::new("journal_id")?,
        SQL::new("company_id")?,
        SQL::new("currency_id AS currency")?,
        SQL::format(
            "invoice_date_due < %s AS late",
            [SqlArg::Value(Value::Date(date_context_today(recs, None).await?))],
        )?,
        SQL::new("SUM(amount_total_signed) AS amount_total_company")?,
        SQL::new("SUM((CASE WHEN move_type IN ('out_refund', 'in_invoice', 'in_receipt') THEN -1 ELSE 1 END) * amount_total) AS amount_total")?,
        SQL::new("COUNT(*)")?,
        SQL::new("TRUE AS to_pay")?,
    ];
    Ok((query, selects))
}

method! {
    /// `_get_to_check_payment_query(self)`: the registered form returns
    /// `[sql_code, [select codes]]`.
    pub(crate) async fn _get_to_check_payment_query(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let (query, selects) = to_check_payment_query(recs).await?;
        Ok(Ret::Value(v!([
            Value::from(query.select(&[])?.sql_tuple().0),
            Value::from_vec(selects.into_iter().map(|select| Value::from(select.sql_tuple().0)).collect::<Vec<_>>()),
        ])))
    }
}

// ---------------------------------------------------------------------------
// `_count_results_and_sum_amounts` (account_journal_dashboard.py:982-1006)
// ---------------------------------------------------------------------------

method! {
    /// `_count_results_and_sum_amounts(self, results_dict, target_currency)`:
    /// Loops on a query result to count the total number of invoices and sum
    /// their amount_total field (expressed in the given target currency).
    /// amount_total must be signed!
    pub(crate) async fn _count_results_and_sum_amounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let results_dict: Value = p.get("results_dict", Value::Bool(false))?;
        let target_currency_id: Value = p.get("target_currency", Value::Bool(false))?;
        p.done()?;
        // if not results_dict: return 0, 0
        if !results_dict.is_truthy() {
            return Ok(Ret::Value(Value::Tuple(vec![Value::Int(0), Value::from(0.0)])));
        }

        let mut total_amount = 0.0f64;
        let mut count = 0i64;
        let company = recs.env().company().await?;
        let today = date_context_today(recs, None).await?;
        let res_currency = recs.model("res.currency");
        let res_company = recs.model("res.company");
        for result in results_dict.as_slice().unwrap_or(&[]) {
            let result = result
                .as_object()
                .ok_or_else(|| OdooError::internal("results_dict must be a list of dicts"))?;
            // document_currency = ResCurrency.browse(result.get('currency'))
            let document_currency = res_currency
                .browse(result.get("currency").and_then(Value::as_i64).map(Id::Db).map(|id| vec![id]).unwrap_or_default());
            // document_company = ResCompany.browse(result.get('company_id')) or company
            let mut document_company = res_company
                .browse(result.get("company_id").and_then(Value::as_i64).map(Id::Db).map(|id| vec![id]).unwrap_or_default());
            if document_company.is_empty() {
                document_company = company.clone();
            }
            // date = result.get('invoice_date') or today
            let invoice_date = result.get("invoice_date").cloned().unwrap_or(Value::Bool(false));
            let date = if invoice_date.is_truthy() { invoice_date } else { Value::Date(today) };
            count += result.get("count").and_then(Value::as_i64).unwrap_or(1);

            // if document_company.currency_id == target_currency:
            let document_company_currency_id = document_company.recs("currency_id").await?;
            if document_company_currency_id.ids() == vec![Id::Db(target_currency_id.as_i64().unwrap_or(-1))] {
                total_amount += result.get("amount_total_company").and_then(Value::as_f64).unwrap_or(0.0);
            } else {
                // total_amount += document_currency._convert(
                //     result.get('amount_total'), target_currency, document_company, date)
                let converted = call_value(
                    &document_currency,
                    "_convert",
                    &[
                        Value::from(result.get("amount_total").and_then(Value::as_f64).unwrap_or(0.0)),
                        target_currency_id.clone(),
                        id_value(&document_company)?,
                        date,
                    ],
                    &Object::new(),
                )
                .await?;
                total_amount += converted.as_f64().unwrap_or(0.0);
            }
        }
        // return count, target_currency.round(total_amount)
        let target_currency = res_currency
            .browse(target_currency_id.as_i64().map(Id::Db).map(|id| vec![id]).unwrap_or_default());
        let rounded = call_value(&target_currency, "round", &[Value::from(total_amount)], &Object::new()).await?;
        Ok(Ret::Value(Value::Tuple(vec![Value::Int(count), rounded])))
    }
}

// ---------------------------------------------------------------------------
// `_get_onboarding_action_data` (account_journal_dashboard.py:1008-1014)
// ---------------------------------------------------------------------------

method! {
    /// `_get_onboarding_action_data(self)`: This method can be overridden by
    /// other localisations to give specific action for Sales Journal
    /// onboarding.
    pub(crate) async fn _get_onboarding_action_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let action = recs
            .env()
            .ref_("account.action_account_config", true)
            .await?
            .ok_or_else(|| OdooError::missing("No matching record found for external id 'account.action_account_config'"))?;
        let action_dict = call_object(&action, "_get_action_dict", &[], &Object::new()).await?;
        Ok(Ret::Value(v!({
            "title": "Activate E-Invoicing",
            "action": Value::Object(action_dict),
        })))
    }
}

// ---------------------------------------------------------------------------
// `_get_journal_dashboard_bank_running_balance` (account_journal_dashboard.py:1016-1059)
// ---------------------------------------------------------------------------

/// `_get_journal_dashboard_bank_running_balance(self)`: per journal id, the
/// `(has_statement_lines, current_statement_balance)` pair. In order to not
/// recompute everything from the start, we take the last bank statement and
/// only sum starting from there.
pub(crate) async fn bank_running_balance(recs: &Records) -> OdooResult<HashMap<i64, (bool, f64)>> {
    let sql = SQL::format(
        r#"
            SELECT journal.id AS journal_id,
                   statement.id AS statement_id,
                   COALESCE(statement.balance_end_real, 0) AS balance_end_real,
                   without_statement.amount AS unlinked_amount,
                   without_statement.count AS unlinked_count
              FROM account_journal journal
         LEFT JOIN LATERAL (  -- select latest statement based on the date
                           SELECT id,
                                  first_line_index,
                                  balance_end_real
                             FROM account_bank_statement
                            WHERE journal_id = journal.id
                              AND company_id = ANY(%s)
                              AND first_line_index IS NOT NULL
                         ORDER BY date DESC, id DESC
                            LIMIT 1
                   ) statement ON TRUE
         LEFT JOIN LATERAL (  -- sum all the lines not linked to a statement with a higher index than the last line of the statement
                           SELECT COALESCE(SUM(stl.amount), 0.0) AS amount,
                                  COUNT(*)
                             FROM account_bank_statement_line stl
                             JOIN account_move move ON move.id = stl.move_id
                            WHERE stl.statement_id IS NULL
                              AND move.state != 'cancel'
                              AND stl.journal_id = journal.id
                              AND stl.company_id = ANY(%s)
                              AND stl.internal_index >= COALESCE(statement.first_line_index, '')
                            LIMIT 1
                   ) without_statement ON TRUE
             WHERE journal.id = ANY(%s)
        "#,
        [
            SqlArg::Value(Value::from_vec(recs.env().companies().await?.int_ids()?)),
            SqlArg::Value(Value::from_vec(recs.env().companies().await?.int_ids()?)),
            SqlArg::Value(super::helpers::ids_param(recs)?),
        ],
    )?;
    let cr = recs.env().cr();
    cr.execute_sql(&sql).await?;
    let mut query_res: HashMap<i64, Object> = HashMap::new();
    for row in cr.dictfetchall().await? {
        if let Some(journal_id) = row.get("journal_id").and_then(Value::as_i64) {
            query_res.insert(journal_id, row);
        }
    }
    let mut result: HashMap<i64, (bool, f64)> = HashMap::new();
    for journal in recs.iter() {
        let journal_id = db_id(&journal.id()?)?;
        let journal_vals = query_res
            .get(&journal_id)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {journal_id} (no running balance for the journal)")))?;
        let statement_id = journal_vals.get("statement_id").cloned().unwrap_or(Value::Bool(false));
        let unlinked_count = journal_vals.get("unlinked_count").cloned().unwrap_or(Value::Bool(false));
        let has_lines = statement_id.is_truthy() || unlinked_count.is_truthy();
        let balance = journal_vals.get("balance_end_real").and_then(Value::as_f64).unwrap_or(0.0)
            + journal_vals.get("unlinked_amount").and_then(Value::as_f64).unwrap_or(0.0);
        result.insert(journal_id, (has_lines, balance));
    }
    Ok(result)
}

method! {
    /// `_get_journal_dashboard_bank_running_balance(self)`: the registered
    /// form returns ``{str(journal_id): [has_statement_lines, balance]}`` (the
    /// Python dict carries int keys, which `json.dumps` stringifies).
    pub(crate) async fn _get_journal_dashboard_bank_running_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let result = bank_running_balance(recs).await?;
        let mut value = Object::new();
        for (journal_id, (has_lines, balance)) in result {
            value.insert(
                journal_id.to_string(),
                Value::from_vec([Value::Bool(has_lines), Value::from(balance)]),
            );
        }
        Ok(Ret::Value(Value::Object(value)))
    }
}

// ---------------------------------------------------------------------------
// `_get_direct_bank_payments` (account_journal_dashboard.py:1061-1087)
// ---------------------------------------------------------------------------

/// `_get_direct_bank_payments(self)`: per journal id, the
/// `(count, balance)` of the matched payments with the journal's default
/// account as outstanding account.
pub(crate) async fn direct_bank_payments(recs: &Records) -> OdooResult<HashMap<i64, (i64, f64)>> {
    let sql = SQL::format(
        r#"
            SELECT move.journal_id AS journal_id,
                   move.company_id AS company_id,
                   move.currency_id AS currency,
                   SUM(CASE
                       WHEN payment.payment_type = 'outbound' THEN -payment.amount
                       ELSE payment.amount
                   END) AS amount_total,
                   SUM(amount_company_currency_signed) AS amount_total_company
              FROM account_payment payment
              JOIN account_move move ON move.origin_payment_id = payment.id
              JOIN account_journal journal ON move.journal_id = journal.id
             WHERE payment.is_matched IS TRUE
               AND move.state = 'posted'
               AND payment.journal_id = ANY(%s)
               AND payment.company_id = ANY(%s)
               AND payment.outstanding_account_id = journal.default_account_id
          GROUP BY move.company_id, move.journal_id, move.currency_id
        "#,
        [
            SqlArg::Value(super::helpers::ids_param(recs)?),
            SqlArg::Value(Value::from_vec(recs.env().companies().await?.int_ids()?)),
        ],
    )?;
    let cr = recs.env().cr();
    cr.execute_sql(&sql).await?;
    let query_result = group_by_journal(cr.dictfetchall().await?);
    let mut result: HashMap<i64, (i64, f64)> = HashMap::new();
    for journal in recs.iter() {
        let journal_id = db_id(&journal.id()?)?;
        // User may have read access on the journal but not on the company
        let mut currency = journal.recs("currency_id").await?;
        if currency.is_empty() {
            currency = journal.recs("company_id").await?.sudo(true).recs("currency_id").await?;
        }
        let rows = grouped_rows(&query_result, journal_id);
        let (count, balance) = count_and_sum(
            recs,
            &Value::from_vec(rows.iter().map(|row| Value::Object(row.clone())).collect::<Vec<_>>()),
            &id_value(&currency)?,
        )
        .await?;
        result.insert(journal_id, (count, balance));
    }
    Ok(result)
}

method! {
    /// `_get_direct_bank_payments(self)`: the registered form returns
    /// ``{str(journal_id): [count, balance]}``.
    pub(crate) async fn _get_direct_bank_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let result = direct_bank_payments(recs).await?;
        let mut value = Object::new();
        for (journal_id, (count, balance)) in result {
            value.insert(
                journal_id.to_string(),
                Value::from_vec([Value::Int(count), Value::from(balance)]),
            );
        }
        Ok(Ret::Value(Value::Object(value)))
    }
}

// ---------------------------------------------------------------------------
// `_get_journal_dashboard_outstanding_payments` (account_journal_dashboard.py:1089-1113)
// ---------------------------------------------------------------------------

/// `_get_journal_dashboard_outstanding_payments(self)`: per journal id, the
/// `(count, balance)` of the unmatched payments of the journal.
pub(crate) async fn outstanding_payments(recs: &Records) -> OdooResult<HashMap<i64, (i64, f64)>> {
    let sql = SQL::format(
        r#"
            SELECT payment.journal_id AS journal_id,
                   payment.company_id AS company_id,
                   payment.currency_id AS currency,
                   SUM(CASE
                       WHEN payment.payment_type = 'outbound' THEN -payment.amount
                       ELSE payment.amount
                   END) AS amount_total,
                   SUM(amount_company_currency_signed) AS amount_total_company
              FROM account_payment payment
              JOIN account_move move ON move.origin_payment_id = payment.id
             WHERE payment.is_matched IS NOT TRUE
               AND move.state = 'posted'
               AND payment.journal_id = ANY(%s)
               AND payment.company_id = ANY(%s)
          GROUP BY payment.company_id, payment.journal_id, payment.currency_id
        "#,
        [
            SqlArg::Value(super::helpers::ids_param(recs)?),
            SqlArg::Value(Value::from_vec(recs.env().companies().await?.int_ids()?)),
        ],
    )?;
    let cr = recs.env().cr();
    cr.execute_sql(&sql).await?;
    let query_result = group_by_journal(cr.dictfetchall().await?);
    let mut result: HashMap<i64, (i64, f64)> = HashMap::new();
    for journal in recs.iter() {
        let journal_id = db_id(&journal.id()?)?;
        // User may have read access on the journal but not on the company
        let mut currency = journal.recs("currency_id").await?;
        if currency.is_empty() {
            currency = recs
                .model("res.currency")
                .browse(
                    journal
                        .recs("company_id")
                        .await?
                        .sudo(true)
                        .get("currency_id")
                        .await?
                        .as_i64()
                        .map(Id::Db)
                        .map(|id| vec![id])
                        .unwrap_or_default(),
                );
        }
        let rows = grouped_rows(&query_result, journal_id);
        let (count, balance) = count_and_sum(
            recs,
            &Value::from_vec(rows.iter().map(|row| Value::Object(row.clone())).collect::<Vec<_>>()),
            &id_value(&currency)?,
        )
        .await?;
        result.insert(journal_id, (count, balance));
    }
    Ok(result)
}

method! {
    /// `_get_journal_dashboard_outstanding_payments(self)`: the registered
    /// form returns ``{str(journal_id): [count, balance]}``.
    pub(crate) async fn _get_journal_dashboard_outstanding_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let result = outstanding_payments(recs).await?;
        let mut value = Object::new();
        for (journal_id, (count, balance)) in result {
            value.insert(
                journal_id.to_string(),
                Value::from_vec([Value::Int(count), Value::from(balance)]),
            );
        }
        Ok(Ret::Value(Value::Object(value)))
    }
}
