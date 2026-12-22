//! The kanban dashboard data of
//! `odoo/addons/account/models/account_journal_dashboard.py` lines 597-914:
//! `_get_journal_dashboard_data_batched`, `_fill_dashboard_data_count`,
//! `_fill_bank_cash_dashboard_data`, `_fill_sale_purchase_dashboard_data`,
//! `_fill_general_dashboard_data` and `_fill_onboarding_data`
//! (unit account-mdl-account_journal_dashboard).
//!
//! The Python `_fill_*` methods mutate the ``dashboard_data`` dict in place.
//! The registered forms here take the mapping and return the updated one (a
//! dynamic call cannot share a mutable dict, see the status file); the typed
//! functions below mutate `&mut Object` and are what the internal callers use.

use std::collections::HashMap;
use std::cmp::Ordering;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::helpers::{
    call_object, call_value, db_id, group_by_journal, grouped_rows, id_value, into_recs,
    into_value, rec_ids_value, ret_value,
};
use super::kpis::count_and_sum;
use super::queries::{
    bills_field_list, direct_bank_payments, draft_sales_purchases_query, open_sale_purchase_query,
    outstanding_payments, to_check_payment_query,
};

/// `dashboard_data[journal.id].update({...})`: merge the values into the
/// entry of one journal (Python raises `KeyError` for a journal with no
/// entry; the port an internal error).
fn update_entry(data: &mut Object, journal_id: i64, vals: Object) -> OdooResult<()> {
    let key = journal_id.to_string();
    let entry = data
        .get_mut(&key)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {journal_id} (no dashboard data for the journal)")))?;
    if let Value::Object(entry) = entry {
        for (key, value) in vals {
            entry.insert(key, value);
        }
        return Ok(());
    }
    Err(OdooError::internal(format!("dashboard data of journal {journal_id} is not a dict")))
}

/// `currency.format(amount)`: the formatted amount, through the method chain.
async fn format_currency(currency: &Records, amount: f64) -> OdooResult<String> {
    let ret = currency.call("format", &[Value::from(amount)], &Object::new()).await?;
    Ok(into_value(ret).to_string())
}

/// The `res.currency` of a journal: its own one, or the company's (the
/// Python `journal.currency_id or ...browse(journal.company_id.sudo().currency_id.id)`).
async fn currency_of_journal(recs: &Records, journal: &Records) -> OdooResult<Records> {
    let currency = journal.recs("currency_id").await?;
    if !currency.is_empty() {
        return Ok(currency);
    }
    let company = journal.recs("company_id").await?;
    let currency_id = company.sudo(true).get("currency_id").await?.to_id();
    Ok(recs
        .model("res.currency")
        .browse(currency_id.map(Id::Db).map(|id| vec![id]).unwrap_or_default()))
}

/// The rows of a per-journal `_read_group` result as a map journal id -> row
/// cells (the Python `{journal: cells for journal, *cells in rows}`).
fn rows_by_id(rows: &Value) -> HashMap<i64, Vec<Value>> {
    let mut map: HashMap<i64, Vec<Value>> = HashMap::new();
    for row in rows.as_slice().unwrap_or(&[]) {
        let items = row.as_slice().unwrap_or(&[]);
        if let Some(journal_id) = items.first().and_then(Value::as_i64) {
            map.insert(journal_id, items.get(1..).unwrap_or_default().to_vec());
        }
    }
    map
}

// ---------------------------------------------------------------------------
// `_get_journal_dashboard_data_batched` (account_journal_dashboard.py:597-612)
// ---------------------------------------------------------------------------

method! {
    /// `_get_journal_dashboard_data_batched(self)`: the dashboard data of
    /// every journal of ``self``, as ``{journal_id: {key: value}}``.
    pub(crate) async fn _get_journal_dashboard_data_batched(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.model("account.move").flush_model(None).await?;
        recs.model("account.move.line").flush_model(None).await?;
        recs.model("account.payment").flush_model(None).await?;

        let mut dashboard_data = Object::new();
        let env_companies = recs.env().companies().await?;
        let env_company = recs.env().company().await?;
        let env_company_id = env_company.ids().first().and_then(Id::as_i64);
        for journal in recs.iter() {
            let journal_id = db_id(&journal.id()?)?;
            let mut entry = Object::new();
            // 'currency_id': journal.currency_id.id or journal.company_id.sudo().currency_id.id
            let currency = journal.recs("currency_id").await?;
            let currency_id = if !currency.is_empty() {
                id_value(&currency)?
            } else {
                journal
                    .recs("company_id")
                    .await?
                    .sudo(true)
                    .get("currency_id")
                    .await?
                    .to_id()
                    .map(Value::Int)
                    .unwrap_or(Value::Bool(false))
            };
            entry.insert("currency_id".to_string(), currency_id);
            // 'show_company': len(self.env.companies) > 1 or journal.company_id.id != self.env.company.id
            let company = journal.recs("company_id").await?;
            let company_id = company.ids().first().and_then(Id::as_i64);
            let show_company = env_companies.len() > 1 || company_id != env_company_id;
            entry.insert("show_company".to_string(), Value::Bool(show_company));
            entry.insert(
                "company_name".to_string(),
                company.sudo(true).get("name").await?,
            );
            dashboard_data.insert(journal_id.to_string(), Value::Object(entry));
        }

        // self._fill_bank_cash_dashboard_data(dashboard_data) — the typed
        // functions mutate the mapping in place, like the Python methods.
        fill_bank_cash_dashboard_data(recs, &mut dashboard_data).await?;
        fill_sale_purchase_dashboard_data(recs, &mut dashboard_data).await?;
        fill_general_dashboard_data(recs, &mut dashboard_data).await?;
        fill_onboarding_data(recs, &mut dashboard_data).await?;
        Ok(Ret::Value(Value::Object(dashboard_data)))
    }
}

// ---------------------------------------------------------------------------
// `_fill_dashboard_data_count` (account_journal_dashboard.py:614-639)
// ---------------------------------------------------------------------------

/// `dashboard_data[journal.id][name] = count` for the records of ``model``
/// matching ``domain``, counted per journal.
async fn fill_dashboard_data_count(
    recs: &Records,
    dashboard_data: &mut Object,
    model: &str,
    name: &str,
    domain: &Value,
) -> OdooResult<()> {
    let companies_ids = rec_ids_value(&recs.env().companies().await?)?;
    let company_domain = call_value(
        &recs.model(model),
        "_check_company_domain",
        &[companies_ids],
        &Object::new(),
    )
    .await?;
    // Domain.AND((company_domain, ('journal_id', 'in', self.ids), domain))
    let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
    domain_items.push(v!(["journal_id", "in", super::helpers::ids_param(recs)?]));
    domain_items.extend(domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default());

    let rows = ret_value(
        recs.model(model)
            .call(
                "_read_group",
                &[],
                &vals! {
                    "domain": Value::from_vec(domain_items),
                    "groupby": v!(["journal_id"]),
                    "aggregates": v!(["__count"]),
                },
            )
            .await?,
        "_read_group",
    )
    .await?;
    let mut counts: HashMap<i64, i64> = HashMap::new();
    for row in rows.as_slice().unwrap_or(&[]) {
        let items = row.as_slice().unwrap_or(&[]);
        if let (Some(journal_id), Some(count)) =
            (items.first().and_then(Value::as_i64), items.get(1).and_then(Value::as_i64))
        {
            counts.insert(journal_id, count);
        }
    }
    for journal in recs.iter() {
        let journal_id = db_id(&journal.id()?)?;
        let mut vals = Object::new();
        vals.insert(name.to_string(), Value::Int(counts.get(&journal_id).copied().unwrap_or(0)));
        update_entry(dashboard_data, journal_id, vals)?;
    }
    Ok(())
}

method! {
    /// `_fill_dashboard_data_count(self, dashboard_data, model, name, domain)`.
    ///
    /// Populate the dashboard data with the result of a count.
    ///
    /// :param dashboard_data: a mapping between a journal ids and the data
    ///   needed to display their dashboard kanban card.
    /// :param model: the model on which to perform the count
    /// :param name: the name of the variable to inject in the dashboard's data
    /// :param domain: the domain of records to count
    ///
    /// Returns the updated ``dashboard_data`` (the Python method mutates it in
    /// place; a dynamic call cannot share the mapping).
    pub(crate) async fn _fill_dashboard_data_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let dashboard_data: Object = p.get("dashboard_data", Object::new())?;
        let model: String = p.get("model", String::new())?;
        let name: String = p.get("name", String::new())?;
        let domain: Value = p.get("domain", v!([]))?;
        p.done()?;
        let mut dashboard_data = dashboard_data;
        fill_dashboard_data_count(recs, &mut dashboard_data, &model, &name, &domain).await?;
        Ok(Ret::Value(Value::Object(dashboard_data)))
    }
}

// ---------------------------------------------------------------------------
// `_fill_bank_cash_dashboard_data` (account_journal_dashboard.py:641-750)
// ---------------------------------------------------------------------------

/// `fill_bank_cash_dashboard_data`: populate all bank and cash journal's data
/// dict with relevant information for the kanban card.
async fn fill_bank_cash_dashboard_data(recs: &Records, dashboard_data: &mut Object) -> OdooResult<()> {
    let bank_cash_journals = recs
        .filtered(|journal| {
            Box::pin(async move {
                let journal_type = journal.get("type").await?.to_string();
                Ok(matches!(journal_type.as_str(), "bank" | "cash" | "credit"))
            })
        })
        .await?;
    if bank_cash_journals.is_empty() {
        return Ok(());
    }

    // Number to reconcile
    let sql = SQL::format(
        r#"
            SELECT st_line.journal_id,
                   COUNT(st_line.id)
              FROM account_bank_statement_line st_line
              JOIN account_move st_line_move ON st_line_move.id = st_line.move_id
             WHERE st_line.journal_id IN %s
               AND st_line.company_id IN %s
               AND st_line.is_reconciled IS NOT TRUE
               AND (st_line_move.review_state IS NULL OR st_line_move.review_state NOT IN ('todo', 'anomaly'))
               AND st_line_move.state = 'posted'
          GROUP BY st_line.journal_id
        "#,
        [
            SqlArg::Value(super::helpers::ids_tuple_param(&bank_cash_journals)?),
            SqlArg::Value(Value::Tuple(
                recs.env().companies().await?.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>(),
            )),
        ],
    )?;
    let cr = recs.env().cr();
    cr.execute_sql(&sql).await?;
    let mut number_to_reconcile: HashMap<i64, i64> = HashMap::new();
    for row in cr.fetchall().await? {
        if let (Some(journal_id), Some(count)) =
            (row.first().and_then(Value::as_i64), row.get(1).and_then(Value::as_i64))
        {
            number_to_reconcile.insert(journal_id, count);
        }
    }

    // Last statement
    // bank_cash_journals.last_statement_id.mapped(lambda s: s.balance_end_real)  # prefetch
    let last_statements = bank_cash_journals.recs("last_statement_id").await?;
    last_statements.mapped("balance_end_real").await?;

    // Payment with method outstanding account == journal default account
    let outstanding_pay_account_balances = outstanding_payments(&bank_cash_journals).await?;
    let direct_payment_balances = direct_bank_payments(&bank_cash_journals).await?;

    // Misc Entries (journal items in the default_account not linked to bank.statement.line)
    let mut misc_domains: Vec<Value> = Vec::new();
    for journal in bank_cash_journals.iter() {
        // date_limit = journal.last_statement_id.date or journal.company_id.sudo().fiscalyear_lock_date
        let statement = journal.recs("last_statement_id").await?;
        let date_limit = if statement.is_empty() {
            Value::Bool(false)
        } else {
            statement.get("date").await?
        };
        let date_limit = if date_limit.is_truthy() {
            date_limit
        } else {
            journal.recs("company_id").await?.sudo(true).get("fiscalyear_lock_date").await?
        };
        let default_account = journal.recs("default_account_id").await?;
        let mut leaves = vec![v!(["account_id", "=", id_value(&default_account)?])];
        if date_limit.is_truthy() {
            leaves.push(v!(["date", ">", date_limit]));
        }
        misc_domains.push(Value::from_vec(leaves));
    }
    // misc_domain = [*_check_company_domain(...), ('statement_line_id', '=', False),
    //                ('parent_state', '=', 'posted'), ('payment_id', '=', False)] + Domain.OR(misc_domain)
    let company_domain = call_value(
        &recs.model("account.move.line"),
        "_check_company_domain",
        &[rec_ids_value(&recs.env().companies().await?)?],
        &Object::new(),
    )
    .await?;
    let mut misc_domain = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
    misc_domain.push(v!(["statement_line_id", "=", false]));
    misc_domain.push(v!(["parent_state", "=", "posted"]));
    misc_domain.push(v!(["payment_id", "=", false]));
    if !misc_domains.is_empty() {
        // Domain.OR of the per-journal domains: '|' * (n - 1) + each domain
        for _ in 0..misc_domains.len().saturating_sub(1) {
            misc_domain.push(Value::from("|"));
        }
        misc_domain.extend(misc_domains);
    }

    let misc_rows = ret_value(
        recs.model("account.move.line")
            .call(
                "_read_group",
                &[],
                &vals! {
                    "domain": Value::from_vec(misc_domain),
                    "aggregates": v!(["amount_currency:sum", "id:count", "currency_id:recordset"]),
                    "groupby": v!(["account_id"]),
                },
            )
            .await?,
        "_read_group",
    )
    .await?;
    // misc_totals: account id -> (balance, count_lines, currencies)
    let mut misc_totals: HashMap<i64, (Value, Value, Value)> = HashMap::new();
    for row in misc_rows.as_slice().unwrap_or(&[]) {
        let items = row.as_slice().unwrap_or(&[]);
        if let Some(account_id) = items.first().and_then(Value::as_i64) {
            misc_totals.insert(
                account_id,
                (
                    items.get(1).cloned().unwrap_or(Value::Bool(false)),
                    items.get(2).cloned().unwrap_or(Value::Bool(false)),
                    items.get(3).cloned().unwrap_or(Value::Bool(false)),
                ),
            );
        }
    }

    // To check
    let to_check_rows = ret_value(
        recs.model("account.bank.statement.line")
            .call(
                "_read_group",
                &[],
                &vals! {
                    "domain": v!([
                        v!(["journal_id", "in", super::helpers::ids_param(&bank_cash_journals)?]),
                        v!(["move_id.company_id", "in", Value::from_vec(recs.env().companies().await?.int_ids()?)]),
                        v!(["move_id.review_state", "in", v!(["todo", "anomaly"])]),
                        v!(["move_id.state", "=", "posted"]),
                    ]),
                    "groupby": v!(["journal_id"]),
                    "aggregates": v!(["amount:sum", "__count"]),
                },
            )
            .await?,
        "_read_group",
    )
    .await?;
    let to_check = rows_by_id(&to_check_rows);

    for journal in bank_cash_journals.iter() {
        let journal_id = db_id(&journal.id()?)?;
        // User may have read access on the journal but not on the company
        let currency = currency_of_journal(recs, &journal).await?;
        let currency_ids = Value::from_vec(currency.int_ids()?);
        // has_outstanding is the count of outstanding payments, like in Python
        let (has_outstanding, outstanding_pay_account_balance) = outstanding_pay_account_balances
            .get(&journal_id)
            .cloned()
            .unwrap_or((0, 0.0));
        let to_check_cells = to_check
            .get(&journal_id)
            .cloned()
            .unwrap_or_else(|| vec![Value::Int(0), Value::Int(0)]);
        let to_check_balance = to_check_cells.first().and_then(Value::as_f64).unwrap_or(0.0);
        let number_to_check = to_check_cells.get(1).and_then(Value::as_i64).unwrap_or(0);
        let default_account = journal.recs("default_account_id").await?;
        let default_account_id = default_account.ids().first().and_then(Id::as_i64);
        // misc_totals.get(journal.default_account_id, (0, 0, currency)) — the
        // default currencies cell is the journal's currency
        let (misc_balance, number_misc, misc_currencies) = match default_account_id {
            Some(account_id) => misc_totals
                .get(&account_id)
                .cloned()
                .unwrap_or((Value::Int(0), Value::Int(0), currency_ids.clone())),
            None => (Value::Int(0), Value::Int(0), currency_ids.clone()),
        };
        let misc_balance = misc_balance.as_f64().unwrap_or(0.0);
        let number_misc = number_misc.as_i64().unwrap_or(0);
        // currency_consistent = misc_currencies == currency
        let currency_consistent = misc_currencies.py_eq(&currency_ids);
        let company = journal.recs("company_id").await?;
        // accessible = journal.company_id.id in journal.company_id._accessible_branches().ids
        let branches = into_recs(
            company.call("_accessible_branches", &[], &Object::new()).await?,
            &recs.model("res.company"),
        )?;
        let company_id = id_value(&company)?;
        let accessible = branches
            .int_ids()?
            .into_iter()
            .any(|id| Value::Int(id).py_eq(&company_id));
        let (nb_direct_payments, direct_payments_balance) = direct_payment_balances
            .get(&journal_id)
            .cloned()
            .unwrap_or((0, 0.0));
        let journal_type = journal.get("type").await?.to_string();
        let drag_drop_settings = v!({
            "image": if matches!(journal_type.as_str(), "bank" | "credit") {
                "/account/static/src/img/bank.svg"
            } else {
                "/web/static/img/rfq.svg"
            },
            "text": "Drop to import transactions",
        });
        // last_statement_visible = (
        //     not journal.company_id.fiscalyear_lock_date
        //     or journal.last_statement_id.date
        //     and journal.company_id.fiscalyear_lock_date < journal.last_statement_id.date)
        let fiscalyear_lock_date = company.get("fiscalyear_lock_date").await?;
        let statement = journal.recs("last_statement_id").await?;
        let statement_date = if statement.is_empty() {
            Value::Bool(false)
        } else {
            statement.get("date").await?
        };
        let last_statement_visible = if !fiscalyear_lock_date.is_truthy() {
            true
        } else {
            statement_date.is_truthy()
                && fiscalyear_lock_date.py_cmp(&statement_date) == Some(Ordering::Less)
        };

        let has_statement_lines = journal.get("has_statement_lines").await?.is_truthy();
        let current_balance = journal.get("current_statement_balance").await?.as_f64().unwrap_or(0.0);
        // 'last_balance': currency.format(journal.last_statement_id.balance_end_real)
        let last_balance = if statement.is_empty() {
            Value::Bool(false)
        } else {
            Value::from(
                format_currency(&statement, statement.get("balance_end_real").await?.as_f64().unwrap_or(0.0))
                    .await?,
            )
        };

        let mut vals = Object::new();
        vals.insert("number_to_check".to_string(), Value::Int(number_to_check));
        vals.insert(
            "to_check_balance".to_string(),
            Value::from(format_currency(&currency, to_check_balance).await?),
        );
        vals.insert(
            "number_to_reconcile".to_string(),
            Value::Int(number_to_reconcile.get(&journal_id).copied().unwrap_or(0)),
        );
        vals.insert(
            "account_balance".to_string(),
            Value::from(format_currency(&currency, current_balance + direct_payments_balance).await?),
        );
        vals.insert(
            "has_at_least_one_statement".to_string(),
            Value::Bool(!statement.is_empty()),
        );
        vals.insert(
            "nb_lines_bank_account_balance".to_string(),
            Value::Bool((has_statement_lines || nb_direct_payments != 0) && accessible),
        );
        vals.insert(
            "outstanding_pay_account_balance".to_string(),
            Value::from(format_currency(&currency, outstanding_pay_account_balance).await?),
        );
        vals.insert(
            "nb_lines_outstanding_pay_account_balance".to_string(),
            Value::Int(has_outstanding),
        );
        vals.insert("last_balance".to_string(), last_balance);
        vals.insert("last_statement_id".to_string(), id_value(&statement)?);
        vals.insert("last_statement_visible".to_string(), Value::Bool(last_statement_visible));
        vals.insert(
            "has_invalid_statements".to_string(),
            journal.get("has_invalid_statements").await?,
        );
        vals.insert(
            "bank_statements_source".to_string(),
            journal.get("bank_statements_source").await?,
        );
        vals.insert("is_sample_data".to_string(), Value::Bool(has_statement_lines));
        vals.insert("nb_misc_operations".to_string(), Value::Int(number_misc));
        vals.insert(
            "misc_class".to_string(),
            Value::from(if !currency_consistent { "text-warning" } else { "" }),
        );
        vals.insert(
            "misc_operations_balance".to_string(),
            if currency_consistent {
                Value::from(format_currency(&currency, misc_balance).await?)
            } else {
                Value::Null
            },
        );
        vals.insert("drag_drop_settings".to_string(), drag_drop_settings);
        update_entry(dashboard_data, journal_id, vals)?;
    }
    Ok(())
}

method! {
    /// `_fill_bank_cash_dashboard_data(self, dashboard_data)`: populate all
    /// bank and cash journal's data dict with relevant information for the
    /// kanban card. Returns the updated ``dashboard_data``.
    pub(crate) async fn _fill_bank_cash_dashboard_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let dashboard_data: Object = p.get("dashboard_data", Object::new())?;
        p.done()?;
        let mut dashboard_data = dashboard_data;
        fill_bank_cash_dashboard_data(recs, &mut dashboard_data).await?;
        Ok(Ret::Value(Value::Object(dashboard_data)))
    }
}

// ---------------------------------------------------------------------------
// `_fill_sale_purchase_dashboard_data` (account_journal_dashboard.py:752-855)
// ---------------------------------------------------------------------------

/// The rows of a query result as the `Value` a dynamic call carries.
fn rows_value(rows: &Vec<Object>) -> Value {
    Value::from_vec(rows.iter().map(|row| Value::Object(row.clone())).collect::<Vec<_>>())
}

/// `fill_sale_purchase_dashboard_data`: populate all sale and purchase
/// journal's data dict with relevant information for the kanban card.
async fn fill_sale_purchase_dashboard_data(recs: &Records, dashboard_data: &mut Object) -> OdooResult<()> {
    let sale_purchase_journals = recs
        .filtered(|journal| {
            Box::pin(async move {
                let journal_type = journal.get("type").await?.to_string();
                Ok(matches!(journal_type.as_str(), "sale" | "purchase"))
            })
        })
        .await?;
    if sale_purchase_journals.is_empty() {
        return Ok(());
    }

    // DRAFTS
    // sql = sale_purchase_journals._get_draft_sales_purchases_query().select(
    //     *self._get_bills_field_list())
    let query = draft_sales_purchases_query(&sale_purchase_journals).await?;
    let sql = query.select(&bills_field_list()?)?;
    let query_results_drafts = group_by_journal(recs.env().execute_query_dict(&sql).await?);

    // WAITING AND LATE BILLS AND PAYMENTS
    let (query, selects) = open_sale_purchase_query(&sale_purchase_journals).await?;
    let sql = SQL::format(
        "%s\n                GROUP BY account_move.company_id, account_move.journal_id, account_move.currency_id, late, to_pay",
        [SqlArg::Sql(query.select(&selects)?)],
    )?;
    let cr = recs.env().cr();
    cr.execute_sql(&sql).await?;
    let query_result = group_by_journal(cr.dictfetchall().await?);
    let mut query_results_to_pay: HashMap<i64, Vec<Object>> = HashMap::new();
    let mut late_query_results: HashMap<i64, Vec<Object>> = HashMap::new();
    for journal in sale_purchase_journals.iter() {
        let journal_id = db_id(&journal.id()?)?;
        let rows = grouped_rows(&query_result, journal_id);
        query_results_to_pay.insert(
            journal_id,
            rows.iter()
                .filter(|row| row.get("to_pay").map(Value::is_truthy).unwrap_or(false))
                .cloned()
                .collect(),
        );
        late_query_results.insert(
            journal_id,
            rows.iter()
                .filter(|row| row.get("late").map(Value::is_truthy).unwrap_or(false))
                .cloned()
                .collect(),
        );
    }

    let (query, selects) = to_check_payment_query(&sale_purchase_journals).await?;
    let sql = SQL::format(
        "%s\n                GROUP BY account_move.company_id, account_move.journal_id, account_move.currency_id, late, to_pay",
        [SqlArg::Sql(query.select(&selects)?)],
    )?;
    cr.execute_sql(&sql).await?;
    let to_check_vals = group_by_journal(cr.dictfetchall().await?);

    let sql = SQL::format_named(
        r#"
            SELECT id, moves_exists
            FROM account_journal journal
            LEFT JOIN LATERAL (
                SELECT EXISTS(SELECT 1
                              FROM account_move move
                              WHERE move.journal_id = journal.id
                              AND move.company_id = ANY (%(companies_ids)s) AND
                                  move.journal_id = ANY (%(journal_ids)s)) AS moves_exists
            ) moves ON TRUE
            WHERE journal.id = ANY (%(journal_ids)s);
        "#,
        &vals! {
            "journal_ids": super::helpers::ids_param(&sale_purchase_journals)?,
            "companies_ids": Value::from_vec(recs.env().companies().await?.int_ids()?),
        },
    )?;
    cr.execute_sql(&sql).await?;
    let mut is_sample_data_by_journal_id: HashMap<i64, bool> = HashMap::new();
    for row in cr.fetchall().await? {
        if let (Some(journal_id), Some(moves_exists)) =
            (row.first().and_then(Value::as_i64), row.get(1))
        {
            is_sample_data_by_journal_id.insert(journal_id, !moves_exists.is_truthy());
        }
    }

    // all_sale_journals = self.env['account.journal'].search([
    //     *self.env['account.journal']._check_company_domain(sale_purchase_journals.company_id),
    //     ('type', '=', 'sale')])
    let company_domain = call_value(
        &recs.model("account.journal"),
        "_check_company_domain",
        &[rec_ids_value(&sale_purchase_journals.recs("company_id").await?)?],
        &Object::new(),
    )
    .await?;
    let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
    domain_items.push(v!(["type", "=", "sale"]));
    let all_sale_journals = recs
        .model("account.journal")
        .search(&Value::from_vec(domain_items), 0, None, None)
        .await?;
    // default_sale_journal_ids = {company_journals[0].id
    //     for company_journals in all_sale_journals.grouped('company_id').values()}
    let mut default_sale_journal_ids: Vec<Value> = Vec::new();
    let grouped = all_sale_journals.grouped_field("company_id").await?;
    for (_key, (_value, company_journals)) in grouped.iter() {
        let first = company_journals.at(0)?;
        default_sale_journal_ids.push(id_value(&first)?);
    }

    for journal in sale_purchase_journals.iter() {
        let journal_id = db_id(&journal.id()?)?;
        // User may have read access on the journal but not on the company
        let currency = currency_of_journal(recs, &journal).await?;
        let currency_id = id_value(&currency)?;
        let empty: Vec<Object> = Vec::new();
        let (number_waiting, sum_waiting) = count_and_sum(
            &journal,
            &rows_value(query_results_to_pay.get(&journal_id).unwrap_or(&empty)),
            &currency_id,
        )
        .await?;
        let (number_draft, sum_draft) = count_and_sum(
            &journal,
            &rows_value(&grouped_rows(&query_results_drafts, journal_id)),
            &currency_id,
        )
        .await?;
        let (number_late, sum_late) = count_and_sum(
            &journal,
            &rows_value(late_query_results.get(&journal_id).unwrap_or(&empty)),
            &currency_id,
        )
        .await?;
        let (number_to_check, sum_to_check) = count_and_sum(
            &journal,
            &rows_value(&grouped_rows(&to_check_vals, journal_id)),
            &currency_id,
        )
        .await?;

        let journal_type = journal.get("type").await?.to_string();
        let mut show_invoice_guide = false;
        let (title_has_sequence_holes, drag_drop_settings, onboarding_action_data);
        if journal_type == "purchase" {
            title_has_sequence_holes = "Irregularities due to draft, cancelled or deleted bills with a sequence number since last lock date.";
            drag_drop_settings = v!({
                "image": "/account/static/src/img/bill.svg",
                "text": "Drop and let the AI process your bills automatically.",
            });
            onboarding_action_data = Value::object();
        } else {
            title_has_sequence_holes = "Irregularities due to draft, cancelled or deleted invoices with a sequence number since last lock date.";
            drag_drop_settings = v!({
                "image": "/web/static/img/quotation.svg",
                "text": "Drop to import your invoices.",
            });
            // show_invoice_guide = journal.id in default_sale_journal_ids
            //     and is_sample_data_by_journal_id[journal.id]
            show_invoice_guide = default_sale_journal_ids.contains(&id_value(&journal)?)
                && is_sample_data_by_journal_id.get(&journal_id).copied().unwrap_or(false);
            onboarding_action_data = if show_invoice_guide {
                Value::Object(call_object(recs, "_get_onboarding_action_data", &[], &Object::new()).await?)
            } else {
                Value::object()
            };
        }

        let sign: f64 = if journal_type == "sale" { 1.0 } else { -1.0 };
        let is_sample = is_sample_data_by_journal_id.get(&journal_id).copied().unwrap_or(false);
        let mut vals = Object::new();
        vals.insert("number_to_check".to_string(), Value::Int(number_to_check));
        vals.insert(
            "to_check_balance".to_string(),
            Value::from(format_currency(&currency, sum_to_check * sign).await?),
        );
        vals.insert(
            "title".to_string(),
            Value::from(if journal_type == "purchase" { "Bills to pay" } else { "Invoices owed to you" }),
        );
        vals.insert("number_draft".to_string(), Value::Int(number_draft));
        vals.insert("number_waiting".to_string(), Value::Int(number_waiting));
        vals.insert("number_late".to_string(), Value::Int(number_late));
        // 'sum_draft': currency.format(sum_draft),  # sign is already handled by the SQL query
        vals.insert("sum_draft".to_string(), Value::from(format_currency(&currency, sum_draft).await?));
        vals.insert(
            "sum_waiting".to_string(),
            Value::from(format_currency(&currency, sum_waiting * sign).await?),
        );
        vals.insert(
            "sum_late".to_string(),
            Value::from(format_currency(&currency, sum_late * sign).await?),
        );
        vals.insert("has_sequence_holes".to_string(), journal.get("has_sequence_holes").await?);
        vals.insert("title_has_sequence_holes".to_string(), Value::from(title_has_sequence_holes));
        vals.insert(
            "has_unhashed_entries".to_string(),
            journal.get("has_unhashed_entries").await?,
        );
        vals.insert("is_sample_data".to_string(), Value::Bool(is_sample));
        vals.insert("has_entries".to_string(), Value::Bool(!is_sample));
        vals.insert("drag_drop_settings".to_string(), drag_drop_settings);
        vals.insert("onboarding_action_data".to_string(), onboarding_action_data);
        vals.insert("show_invoice_guide".to_string(), Value::Bool(show_invoice_guide));
        update_entry(dashboard_data, journal_id, vals)?;
    }
    Ok(())
}

method! {
    /// `_fill_sale_purchase_dashboard_data(self, dashboard_data)`: populate
    /// all sale and purchase journal's data dict with relevant information
    /// for the kanban card. Returns the updated ``dashboard_data``.
    pub(crate) async fn _fill_sale_purchase_dashboard_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let dashboard_data: Object = p.get("dashboard_data", Object::new())?;
        p.done()?;
        let mut dashboard_data = dashboard_data;
        fill_sale_purchase_dashboard_data(recs, &mut dashboard_data).await?;
        Ok(Ret::Value(Value::Object(dashboard_data)))
    }
}

// ---------------------------------------------------------------------------
// `_fill_general_dashboard_data` (account_journal_dashboard.py:857-885)
// ---------------------------------------------------------------------------

/// `fill_general_dashboard_data`: populate all miscelaneous journal's data
/// dict with relevant information for the kanban card.
async fn fill_general_dashboard_data(recs: &Records, dashboard_data: &mut Object) -> OdooResult<()> {
    let general_journals = recs
        .filtered(|journal| {
            Box::pin(async move { Ok(journal.get("type").await?.as_str() == Some("general")) })
        })
        .await?;
    if general_journals.is_empty() {
        return Ok(());
    }
    let company_domain = call_value(
        &recs.model("account.move"),
        "_check_company_domain",
        &[rec_ids_value(&recs.env().companies().await?)?],
        &Object::new(),
    )
    .await?;
    let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
    domain_items.push(v!(["journal_id", "in", super::helpers::ids_param(&general_journals)?]));
    domain_items.push(v!(["state", "=", "draft"]));
    domain_items.push(v!(["auto_post", "=", "no"]));
    let rows = ret_value(
        recs.model("account.move")
            .call(
                "_read_group",
                &[],
                &vals! {
                    "domain": Value::from_vec(domain_items),
                    "groupby": v!(["journal_id"]),
                    "aggregates": v!(["__count"]),
                },
            )
            .await?,
        "_read_group",
    )
    .await?;
    let mut draft_vals: HashMap<i64, i64> = HashMap::new();
    for row in rows.as_slice().unwrap_or(&[]) {
        let items = row.as_slice().unwrap_or(&[]);
        if let (Some(journal_id), Some(count)) =
            (items.first().and_then(Value::as_i64), items.get(1).and_then(Value::as_i64))
        {
            draft_vals.insert(journal_id, count);
        }
    }
    for journal in general_journals.iter() {
        let journal_id = db_id(&journal.id()?)?;
        let drag_drop_settings = v!({
            "image": "/web/static/img/folder.svg",
            "text": "Drop to create journal entries with attachments.",
            "group": "account.group_account_user",
        });
        let mut vals = Object::new();
        vals.insert(
            "number_draft".to_string(),
            Value::Int(draft_vals.get(&journal_id).copied().unwrap_or(0)),
        );
        vals.insert("drag_drop_settings".to_string(), drag_drop_settings);
        update_entry(dashboard_data, journal_id, vals)?;
    }
    Ok(())
}

method! {
    /// `_fill_general_dashboard_data(self, dashboard_data)`: populate all
    /// miscelaneous journal's data dict with relevant information for the
    /// kanban card. Returns the updated ``dashboard_data``.
    pub(crate) async fn _fill_general_dashboard_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let dashboard_data: Object = p.get("dashboard_data", Object::new())?;
        p.done()?;
        let mut dashboard_data = dashboard_data;
        fill_general_dashboard_data(recs, &mut dashboard_data).await?;
        Ok(Ret::Value(Value::Object(dashboard_data)))
    }
}

// ---------------------------------------------------------------------------
// `_fill_onboarding_data` (account_journal_dashboard.py:887-914)
// ---------------------------------------------------------------------------

/// `fill_onboarding_data`: populate journals with onboarding data if they
/// have no entries.
async fn fill_onboarding_data(recs: &Records, dashboard_data: &mut Object) -> OdooResult<()> {
    // journal_onboarding_map = {'sale': 'account_invoice', 'general': 'account_return_dashboard'}
    let route_of_type = |journal_type: &str| match journal_type {
        "sale" => Some("account_invoice"),
        "general" => Some("account_return_dashboard"),
        _ => None,
    };
    let routes = ["account_invoice", "account_return_dashboard"];
    // onboarding_data = defaultdict(dict) — company id -> route name -> values
    let mut onboarding_data: HashMap<i64, Object> = HashMap::new();
    let onboarding_progresses = recs
        .model("onboarding.progress")
        .sudo(true)
        .search(
            &v!([
                v!(["onboarding_id.route_name", "in", Value::from_vec(routes.iter().map(|route| Value::from(*route)).collect::<Vec<_>>())]),
                v!(["company_id", "in", rec_ids_value(&recs.recs("company_id").await?)?]),
            ]),
            0,
            None,
            None,
        )
        .await?;
    for progress in onboarding_progresses.iter() {
        let ob = progress.recs("onboarding_id").await?;
        let company = progress.recs("company_id").await?;
        // ob_vals = ob.with_company(progress.company_id)._prepare_rendering_values()
        let ob_with_company = ob.with_company(&company).await?;
        let mut ob_vals = call_object(&ob_with_company, "_prepare_rendering_values", &[], &Object::new()).await?;
        let route_name = ob.get("route_name").await?.to_string();
        let company_id = db_id(&company.id()?)?;
        ob_vals.insert(
            "current_onboarding_state".to_string(),
            ob.get("current_onboarding_state").await?,
        );
        // onboarding_data[progress.company_id][ob.route_name]['steps'] = [
        //     {...} for step in ob_vals['steps']]
        let steps_value = ob_vals.get("steps").cloned().unwrap_or(Value::Bool(false));
        let state_value = ob_vals.get("state").cloned().unwrap_or(Value::Bool(false));
        let mut steps: Vec<Value> = Vec::new();
        for step in steps_value.as_slice().unwrap_or(&[]) {
            let step_id = step.get("id").cloned().unwrap_or(Value::Bool(false));
            let state = state_value
                .as_object()
                .and_then(|state| state.get(&step_id.to_string()))
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("KeyError: {}", step_id.py_repr())))?;
            steps.push(v!({
                "id": step_id,
                "title": step.get("title").cloned().unwrap_or(Value::Bool(false)),
                "description": step.get("description").cloned().unwrap_or(Value::Bool(false)),
                "state": state,
                "action": step.get("panel_step_open_action_name").cloned().unwrap_or(Value::Bool(false)),
            }));
        }
        ob_vals.insert("steps".to_string(), Value::from_vec(steps));
        onboarding_data
            .entry(company_id)
            .or_default()
            .insert(route_name, Value::Object(ob_vals));
    }

    for journal in recs.iter() {
        let journal_id = db_id(&journal.id()?)?;
        let journal_type = journal.get("type").await?.to_string();
        let company = journal.recs("company_id").await?;
        let company_id = company.ids().first().and_then(Id::as_i64);
        // dashboard_data[journal.id]['onboarding'] =
        //     onboarding_data[journal.company_id].get(journal_onboarding_map.get(journal.type))
        let onboarding = match route_of_type(&journal_type).zip(company_id) {
            Some((route, company_id)) => onboarding_data
                .get(&company_id)
                .and_then(|routes| routes.get(route))
                .cloned()
                .unwrap_or(Value::Null),
            None => Value::Null,
        };
        let mut vals = Object::new();
        vals.insert("onboarding".to_string(), onboarding);
        update_entry(dashboard_data, journal_id, vals)?;
    }
    Ok(())
}

method! {
    /// `_fill_onboarding_data(self, dashboard_data)`: populate journals with
    /// onboarding data if they have no entries. Returns the updated
    /// ``dashboard_data``.
    pub(crate) async fn _fill_onboarding_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let dashboard_data: Object = p.get("dashboard_data", Object::new())?;
        p.done()?;
        let mut dashboard_data = dashboard_data;
        fill_onboarding_data(recs, &mut dashboard_data).await?;
        Ok(Ret::Value(Value::Object(dashboard_data)))
    }
}
