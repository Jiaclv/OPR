//! The dashboard KPIs of `odoo/addons/account/models/account_journal_dashboard.py`
//! lines 89-269: `_get_profitability_kpi_amounts`, `_get_sale_purchase_kpi_amounts`,
//! `_get_cashflow_kpi_amount` and `get_account_dashboard_kpis`
//! (unit account-mdl-account_journal_dashboard).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::fields_temporal::{date_context_today, subtract};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;
use odoo_tools::date_utils::RelativeDelta;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::helpers::{
    call_object, call_value, date_of_value, float_or_zero, group_by_journal, grouped_rows,
    id_value, into_value, ret_value,
};
use super::queries::open_sale_purchase_query;

// ---------------------------------------------------------------------------
// `_get_profitability_kpi_amounts` (account_journal_dashboard.py:89-132)
// ---------------------------------------------------------------------------

method! {
    /// `_get_profitability_kpi_amounts(self)` (an `@api.model`): the income
    /// and expenses of the fiscal year, from the posted journal items of the
    /// income and expense accounts.
    pub(crate) async fn _get_profitability_kpi_amounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let companies = recs.env().companies().await?;
        let today = date_context_today(recs, None).await?;

        // fiscal_year = self.env.company.compute_fiscalyear_dates(today)
        let env_company = recs.env().company().await?;
        let fiscal_year = call_object(
            &env_company,
            "compute_fiscalyear_dates",
            &[Value::Date(today)],
            &Object::new(),
        )
        .await?;
        let date_from = date_of_value(fiscal_year.get("date_from").unwrap_or(&Value::Bool(false)))?;
        let date_to = date_of_value(fiscal_year.get("date_to").unwrap_or(&Value::Bool(false)))?;

        // profit_and_loss_report = self.env.ref('account_reports.profit_and_loss',
        //                                       raise_if_not_found=False)
        let profit_and_loss_report = recs.env().ref_("account_reports.profit_and_loss", false).await?;
        let currency_translation = match profit_and_loss_report.as_ref() {
            Some(report) => report.sudo(true).get("currency_translation").await?,
            None => v!("current"),
        };

        // balances = dict(self.env['account.move.line'].sudo().with_context(
        //     currency_translation=..., date_to=today,
        // )._read_group(domain=[...], groupby=['account_id.account_type'],
        //               aggregates=['consolidation_balance:sum']))
        let companies_ids = Value::from_vec(companies.int_ids()?);
        let rows = ret_value(
            recs.model("account.move.line")
                .sudo(true)
                .with_context(vals! {
                    "currency_translation": currency_translation,
                    "date_to": Value::Date(today),
                })
                .call(
                    "_read_group",
                    &[],
                    &vals! {
                        "domain": v!([
                            v!(["parent_state", "=", "posted"]),
                            v!(["date", ">=", date_from]),
                            v!(["date", "<=", date_to]),
                            v!(["company_id", "in", companies_ids]),
                            v!(["account_id.account_type", "in", v!(["income", "expense", "expense_direct_cost", "expense_depreciation"])]),
                        ]),
                        "groupby": v!(["account_id.account_type"]),
                        "aggregates": v!(["consolidation_balance:sum"]),
                    },
                )
                .await?,
            "_read_group",
        )
        .await?;
        let mut balances: HashMap<String, f64> = HashMap::new();
        for row in rows.as_slice().unwrap_or(&[]) {
            let items = row.as_slice().unwrap_or(&[]);
            let key = items.first().map(Value::to_string).unwrap_or_default();
            let value = items.get(1).map(|v| v.as_f64().unwrap_or(0.0)).unwrap_or(0.0);
            balances.insert(key, value);
        }

        let income = -balances.get("income").copied().unwrap_or(0.0);
        let expenses = balances.get("expense").copied().unwrap_or(0.0)
            + balances.get("expense_direct_cost").copied().unwrap_or(0.0)
            + balances.get("expense_depreciation").copied().unwrap_or(0.0);

        Ok(Ret::Value(v!({"income": income, "expenses": expenses})))
    }
}

// ---------------------------------------------------------------------------
// `_get_sale_purchase_kpi_amounts` (account_journal_dashboard.py:134-163)
// ---------------------------------------------------------------------------

method! {
    /// `_get_sale_purchase_kpi_amounts(self)` (an `@api.model`): the unpaid
    /// customer and supplier amounts, per journal type.
    pub(crate) async fn _get_sale_purchase_kpi_amounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut amounts: HashMap<&str, f64> = HashMap::from([("sale", 0.0), ("purchase", 0.0)]);
        let domain = v!([
            v!(["type", "in", v!(["sale", "purchase"])]),
            v!(["company_id", "in", Value::from_vec(recs.env().companies().await?.int_ids()?)]),
        ]);
        let journals = recs.search(&domain, 0, None, None).await?;
        if journals.is_empty() {
            return Ok(Ret::Value(v!({"sale": 0.0, "purchase": 0.0})));
        }

        let (query, selects) = open_sale_purchase_query(&journals).await?;
        let sql = SQL::format(
            "%s\n                GROUP BY account_move.company_id, account_move.journal_id, account_move.currency_id, late, to_pay",
            [SqlArg::Sql(query.select(&selects)?)],
        )?;
        let cr = recs.env().cr();
        cr.execute_sql(&sql).await?;
        let query_result = group_by_journal(cr.dictfetchall().await?);

        let env_company = recs.env().company().await?;
        let currency = env_company.recs("currency_id").await?;
        let currency_id = id_value(&currency)?;
        for journal_type in ["sale", "purchase"] {
            let journals_of_type = journals
                .filtered(|journal| {
                    Box::pin(async move {
                        Ok(journal.get("type").await?.as_str() == Some(journal_type))
                    })
                })
                .await?;
            // to_pay_results = [row for journal in journals_of_type
            //                   for row in query_result[journal.id] if row['to_pay']]
            let mut to_pay_results: Vec<Value> = Vec::new();
            for journal in journals_of_type.iter() {
                let journal_id = super::helpers::db_id(&journal.id()?)?;
                for row in grouped_rows(&query_result, journal_id) {
                    if row.get("to_pay").map(Value::is_truthy).unwrap_or(false) {
                        to_pay_results.push(Value::Object(row));
                    }
                }
            }
            // _count, amounts[journal_type] = journals_of_type._count_results_and_sum_amounts(
            //     to_pay_results, self.env.company.currency_id)
            let (_count, amount) = count_and_sum(
                &journals_of_type,
                &Value::from_vec(to_pay_results),
                &currency_id,
            )
            .await?;
            amounts.insert(journal_type, amount);
        }
        Ok(Ret::Value(v!({
            "sale": amounts["sale"],
            "purchase": amounts["purchase"],
        })))
    }
}

/// `recs._count_results_and_sum_amounts(rows, target_currency)` through the
/// method chain: unpack the `(count, amount)` tuple it returns.
pub(crate) async fn count_and_sum(
    recs: &Records,
    rows: &Value,
    currency_id: &Value,
) -> OdooResult<(i64, f64)> {
    let result = call_value(
        recs,
        "_count_results_and_sum_amounts",
        &[rows.clone(), currency_id.clone()],
        &Object::new(),
    )
    .await?;
    let items = result
        .as_slice()
        .ok_or_else(|| OdooError::internal("_count_results_and_sum_amounts did not return a tuple"))?;
    let count = items.first().and_then(Value::as_i64).unwrap_or(0);
    let amount = items.get(1).and_then(Value::as_f64).unwrap_or(0.0);
    Ok((count, amount))
}

// ---------------------------------------------------------------------------
// `_get_cashflow_kpi_amount` (account_journal_dashboard.py:165-183)
// ---------------------------------------------------------------------------

method! {
    /// `_get_cashflow_kpi_amount(self)` (an `@api.model`): the cash in minus
    /// the cash out of the bank/cash/credit journals of the last 12 months.
    pub(crate) async fn _get_cashflow_kpi_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let today = date_context_today(recs, None).await?;
        // date_from = fields.Date.subtract(fields.Date.context_today(self), months=12)
        let date_from = subtract(today, RelativeDelta::months(12))?;
        let domain = v!([
            v!(["company_id", "in", Value::from_vec(recs.env().companies().await?.int_ids()?)]),
            v!(["journal_id.type", "in", v!(["bank", "cash", "credit"])]),
            v!(["date", ">=", date_from]),
            v!(["account_type", "in", v!(["asset_cash", "liability_credit_card"])]),
        ]);
        let query: Query = recs
            .model("account.move.line")
            ._search(&odoo_orm::domains::Domain::new(&domain)?, 0, None, None, true, false)
            .await?;
        let table = query.table();
        // table.statement_line_id.amount: the joined table of the m2o, then
        // the SQL of its `amount` field (Python `table.statement_line_id.amount`)
        let stl_table = table.join_field("statement_line_id").await?;
        let balance = table.get_field_sql("consolidation_balance").await?;
        let amount = stl_table.get_field_sql("amount").await?;

        let rows = recs
            .env()
            .execute_query(&query.select(&[
                SQL::format(
                    "COALESCE(SUM(%s) FILTER (WHERE %s > 0 AND %s > 0), 0.0)",
                    [
                        SqlArg::Sql(balance.clone()),
                        SqlArg::Sql(amount.clone()),
                        SqlArg::Sql(balance.clone()),
                    ],
                )?,
                SQL::format(
                    "COALESCE(SUM(-%s) FILTER (WHERE %s < 0 AND %s < 0), 0.0)",
                    [
                        SqlArg::Sql(balance.clone()),
                        SqlArg::Sql(amount.clone()),
                        SqlArg::Sql(balance.clone()),
                    ],
                )?,
            ])?)
            .await?;
        let first = rows
            .first()
            .ok_or_else(|| OdooError::internal("the cashflow query returned no row"))?;
        let cash_in = first.first().and_then(Value::as_f64).unwrap_or(0.0);
        let cash_out = first.get(1).and_then(Value::as_f64).unwrap_or(0.0);
        Ok(Ret::Value(Value::from(cash_in - cash_out)))
    }
}

// ---------------------------------------------------------------------------
// `get_account_dashboard_kpis` (account_journal_dashboard.py:185-269)
// ---------------------------------------------------------------------------

method! {
    /// `get_account_dashboard_kpis(self)` (an `@api.model`): the KPI cards of
    /// the accounting dashboard.
    pub(crate) async fn get_account_dashboard_kpis(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // if not self.env.user.has_groups('account.group_account_basic,account.group_account_readonly'):
        let has_groups = into_value(
            recs.env()
                .user()
                .call(
                    "has_groups",
                    &[v!("account.group_account_basic,account.group_account_readonly")],
                    &Object::new(),
                )
                .await?,
        );
        if !has_groups.is_truthy() {
            // AccessError(self.env._("You do not have access to the Accounting Dashboard."))
            return Err(OdooError::access("You do not have access to the Accounting Dashboard."));
        }
        let disable_kpis = call_value(
            &recs.model("ir.config_parameter").sudo(true),
            "get_bool",
            &[v!("account.disable_dashboard_kpis")],
            &Object::new(),
        )
        .await?;
        if disable_kpis.is_truthy() {
            return Ok(Ret::Value(v!([])));
        }

        let currency = recs.env().company().await?.recs("currency_id").await?;

        // def format_amount(amount):
        //     return formatLang(self.env, currency.round(amount), currency_obj=currency)
        async fn format_amount(recs: &Records, currency: &Records, amount: f64) -> OdooResult<String> {
            let rounded = call_value(currency, "round", &[Value::from(amount)], &Object::new()).await?;
            let rounded = rounded.as_f64().unwrap_or(0.0);
            super::helpers::format_lang_with_currency(recs, rounded, currency).await
        }

        let profitability = ret_value(
            recs.call("_get_profitability_kpi_amounts", &[], &Object::new()).await?,
            "_get_profitability_kpi_amounts",
        )
        .await?;
        let income = profitability.get("income").and_then(Value::as_f64).unwrap_or(0.0);
        let expenses = profitability.get("expenses").and_then(Value::as_f64).unwrap_or(0.0);

        let invoice_analysis_action =
            super::helpers::env_ref(recs, "account.action_account_invoice_report_all").await?;
        let profit_and_loss_action = recs.env().ref_("account_reports.action_account_report_pl", false).await?;
        let aged_receivable_action = recs.env().ref_("account_reports.action_account_report_ar", false).await?;
        let aged_payable_action = recs.env().ref_("account_reports.action_account_report_ap", false).await?;
        let cashflow_analysis_action = recs.env().ref_("account.action_account_cashflow_analysis", false).await?;
        let invoice_layout_action =
            super::helpers::env_ref(recs, "account.action_base_document_layout_configurator").await?;

        let unpaid = ret_value(
            recs.call("_get_sale_purchase_kpi_amounts", &[], &Object::new()).await?,
            "_get_sale_purchase_kpi_amounts",
        )
        .await?;
        let customer_unpaid = unpaid.get("sale").and_then(Value::as_f64).unwrap_or(0.0);
        let supplier_unpaid = -unpaid.get("purchase").and_then(Value::as_f64).unwrap_or(0.0);
        let cashflow_amount = float_or_zero(Some(
            &call_value(recs, "_get_cashflow_kpi_amount", &[], &Object::new()).await?,
        ));

        let mut cards: Vec<Value> = Vec::new();
        cards.push(v!({
            "id": "invoices",
            "name": "Invoices",
            "value": format_amount(recs, &currency, income).await?,
            "action_id": id_value(&invoice_analysis_action)?,
        }));
        cards.push(v!({
            "id": "expenses",
            "name": "Expenses",
            "value": format_amount(recs, &currency, expenses).await?,
            "action_id": match profit_and_loss_action.as_ref() {
                Some(action) => id_value(action)?,
                None => Value::Bool(false),
            },
        }));
        cards.push(v!({
            "id": "cash",
            "name": "Cash",
            "value": format_amount(recs, &currency, cashflow_amount).await?,
            "action_id": match cashflow_analysis_action.as_ref() {
                Some(action) => id_value(action)?,
                None => Value::Bool(false),
            },
        }));
        cards.push(v!({
            "id": "receivable",
            "name": "Receivable",
            "value": format_amount(recs, &currency, customer_unpaid).await?,
            "action_id": match aged_receivable_action.as_ref() {
                Some(action) => id_value(action)?,
                None => Value::Bool(false),
            },
        }));
        cards.push(v!({
            "id": "payable",
            "name": "Payable",
            "value": format_amount(recs, &currency, supplier_unpaid).await?,
            "action_id": match aged_payable_action.as_ref() {
                Some(action) => id_value(action)?,
                None => Value::Bool(false),
            },
        }));

        // if (self.env.user.has_group('account.group_account_basic')
        //         and not self.env.company.external_report_layout_id):
        let has_basic = into_value(
            recs.env()
                .user()
                .call("has_group", &[v!("account.group_account_basic")], &Object::new())
                .await?,
        );
        let env_company = recs.env().company().await?;
        let has_layout = env_company.get("external_report_layout_id").await?.is_truthy();
        if has_basic.is_truthy() && !has_layout {
            cards.push(v!({
                "id": "invoice_layout",
                "name": "Setup Your Invoice Layout",
                "is_invoice_layout_card": true,
                "image": "/web/static/img/mimetypes/document.svg",
                "action_id": id_value(&invoice_layout_action)?,
            }));
        }

        Ok(Ret::Value(Value::from_vec(cards)))
    }
}
